//! Provider-owned URLs and credentials; caller headers never cross this boundary.
use crate::{
    Request, Workload,
    codec::{ChatFormat, CodecError, anthropic, gemini, openai},
    config::{EndpointPath, Provider, ProviderKind},
    runtime::BuildError,
};
use reqwest::{
    Client, Url,
    header::{HeaderName, HeaderValue},
};
use serde_json::Value;

pub(crate) struct Driver {
    client: Client,
    base: Url,
    endpoint: Option<EndpointPath>,
    kind: ProviderKind,
    pub(crate) format: ChatFormat,
    pub(crate) native_chat: bool,
    credential: Option<(HeaderName, HeaderValue)>,
    auth: Option<openlynx_authn::outbound::KeyAuth>,
}

/// Several wire APIs on one upstream target share a connection pool and credentials.
pub(crate) struct Drivers {
    primary: Driver,
    alternatives: Vec<Driver>,
}

impl Drivers {
    pub(crate) fn new(config: &Provider) -> Result<Self, BuildError> {
        let mut base = Url::parse(&config.base_url).map_err(|_| BuildError)?;
        base.set_path(&format!("{}/", base.path().trim_end_matches('/')));
        let mut client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never());
        if let Some(url) = config.transport.proxy().map_err(|_| BuildError)? {
            client = client.proxy(reqwest::Proxy::all(url).map_err(|_| BuildError)?);
        }
        if config.transport.http1_only {
            client = client.http1_only();
        }
        let client = client.build().map_err(|_| BuildError)?;
        let mut endpoints = config.endpoints.iter();
        let build = |endpoint| Driver::new(config, client.clone(), base.clone(), endpoint);
        Ok(Self {
            primary: build(endpoints.next())?,
            alternatives: endpoints
                .map(|path| build(Some(path)))
                .collect::<Result<_, _>>()?,
        })
    }

    pub(crate) fn select(&self, workload: Workload, format: ChatFormat) -> Option<&Driver> {
        let mut matching = std::iter::once(&self.primary)
            .chain(&self.alternatives)
            .filter(|d| {
                d.endpoint
                    .as_ref()
                    .is_none_or(|path| path.workload() == workload)
            });
        let first = matching.next()?;
        if first.format == format {
            Some(first)
        } else {
            Some(matching.find(|d| d.format == format).unwrap_or(first))
        }
    }
}

impl Driver {
    fn new(
        config: &Provider,
        client: Client,
        base: Url,
        endpoint: Option<&EndpointPath>,
    ) -> Result<Self, BuildError> {
        let kind = endpoint.map_or(config.kind, EndpointPath::kind);
        let credential = config
            .api_key
            .as_ref()
            .map(|secret| {
                let (name, value) = match kind {
                    ProviderKind::Openai => ("authorization", format!("Bearer {secret}")),
                    ProviderKind::Anthropic => ("x-api-key", secret.clone()),
                    ProviderKind::Gemini => ("x-goog-api-key", secret.clone()),
                };
                let mut value = HeaderValue::from_str(&value).map_err(|_| BuildError)?;
                value.set_sensitive(true);
                Ok::<_, BuildError>((HeaderName::from_static(name), value))
            })
            .transpose()?;
        Ok(Self {
            client,
            base,
            endpoint: endpoint.cloned(),
            kind,
            native_chat: config.native_chat,
            format: endpoint.map_or_else(
                || ChatFormat::for_provider(kind, config.api),
                EndpointPath::format,
            ),
            credential,
            auth: config.auth.clone(),
        })
    }

    pub(crate) fn encode(&self, request: &Request) -> Result<Value, CodecError> {
        match (self.format, request) {
            (ChatFormat::OpenAiChat, Request::Chat(request)) => openai::encode_chat(request),
            (ChatFormat::OpenAiResponses, Request::Chat(request)) => {
                openai::responses::encode_chat(request)
            }
            (ChatFormat::OpenAiChat, Request::Embedding(request)) => {
                openai::encode_embedding(request)
            }
            (ChatFormat::Anthropic, Request::Chat(request)) => anthropic::encode_chat(request),
            (ChatFormat::Gemini, Request::Chat(request)) => gemini::encode_chat(request),
            _ => Err(CodecError("provider does not support this workload".into())),
        }
    }

    pub(crate) async fn send(
        &self,
        workload: Workload,
        model: &str,
        streaming: bool,
        body: &Value,
    ) -> Result<reqwest::Response, reqwest::Error> {
        let mut url = self.request_url(workload, model, streaming);
        let mut headers = reqwest::header::HeaderMap::new();
        if let Some(auth) = &self.auth {
            auth.apply(&mut url, &mut headers)
                .expect("validated upstream auth");
        }
        let mut builder = self.client.post(url).headers(headers).json(body);
        if let Some((name, value)) = &self.credential {
            builder = builder.header(name, value);
        }
        if self.kind == ProviderKind::Anthropic {
            builder = builder.header("anthropic-version", "2023-06-01");
        }
        builder.send().await
    }

    fn request_url(&self, workload: Workload, model: &str, streaming: bool) -> Url {
        let mut url = self.base.clone();
        if let Some(endpoint) = &self.endpoint {
            return endpoint.resolve(url, model, streaming);
        }
        // Model names are validated as a single safe segment during candidate construction.
        let endpoint = match (self.format, workload) {
            (ChatFormat::OpenAiChat, Workload::Embedding) => "embeddings".to_owned(),
            (ChatFormat::OpenAiChat, _) => "chat/completions".to_owned(),
            (ChatFormat::OpenAiResponses, _) => "responses".to_owned(),
            (ChatFormat::Anthropic, _) => "messages".to_owned(),
            (ChatFormat::Gemini, _) => format!(
                "models/{}:{}",
                model.strip_prefix("models/").unwrap_or(model),
                if streaming {
                    "streamGenerateContent"
                } else {
                    "generateContent"
                }
            ),
        };
        url.set_path(&format!("{}{endpoint}", self.base.path()));
        if self.kind == ProviderKind::Gemini && streaming {
            url.query_pairs_mut().append_pair("alt", "sse");
        }
        url
    }
}
