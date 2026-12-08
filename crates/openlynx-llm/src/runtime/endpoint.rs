use super::Failure;
use crate::{
    Request, Workload,
    codec::{ChatFormat, anthropic, gemini, openai},
    config::ProviderKind,
};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use serde_json::Value;

/// Canonical public inference and discovery paths, shared with endpoint discovery.
pub mod paths {
    pub const MODELS: &str = "/v1/models";
    pub const CHAT_COMPLETIONS: &str = "/v1/chat/completions";
    pub const RESPONSES: &str = "/v1/responses";
    pub const MESSAGES: &str = "/v1/messages";
    pub const EMBEDDINGS: &str = "/v1/embeddings";
    pub const GENERATE_CONTENT: &str = "/v1beta/models/{model}:generateContent";
    pub const STREAM_GENERATE_CONTENT: &str = "/v1beta/models/{model}:streamGenerateContent";
}

pub(super) struct Endpoint {
    pub kind: ProviderKind,
    pub format: ChatFormat,
    pub workload: Workload,
    pub(super) model: Option<String>,
    pub(super) streaming: bool,
}

#[derive(Clone, Copy)]
pub(super) enum Route {
    Models,
    Inference(ChatFormat, Workload),
    Unknown,
}

impl Route {
    pub(super) fn identify(path: &str) -> Self {
        match path {
            paths::MODELS => Self::Models,
            paths::CHAT_COMPLETIONS => Self::Inference(ChatFormat::OpenAiChat, Workload::Chat),
            paths::RESPONSES => Self::Inference(ChatFormat::OpenAiResponses, Workload::Chat),
            paths::EMBEDDINGS => Self::Inference(ChatFormat::OpenAiChat, Workload::Embedding),
            paths::MESSAGES => Self::Inference(ChatFormat::Anthropic, Workload::Chat),
            path if path.starts_with("/v1beta/models/") || path.starts_with("/v1/models/") => {
                Self::Inference(ChatFormat::Gemini, Workload::Chat)
            }
            _ => Self::Unknown,
        }
    }

    pub(super) fn protocol(self) -> &'static str {
        match self {
            Self::Models => "openai_models",
            Self::Inference(format, workload) => crate::observation::protocol(format, workload),
            Self::Unknown => "unknown",
        }
    }

    pub(super) fn kind(self) -> ProviderKind {
        match self {
            Self::Inference(ChatFormat::Anthropic, _) => ProviderKind::Anthropic,
            Self::Inference(ChatFormat::Gemini, _) => ProviderKind::Gemini,
            _ => ProviderKind::Openai,
        }
    }

    pub(super) fn parse(self, uri: &Uri, method: &Method) -> Result<Endpoint, Failure> {
        let Self::Inference(format, workload) = self else {
            return Err(Failure::new(
                StatusCode::NOT_FOUND,
                "not_found",
                "Unknown endpoint",
            ));
        };
        let kind = self.kind();
        let (model, streaming) = if format == ChatFormat::Gemini {
            let (_, model_path) = uri
                .path()
                .split_once("/models/")
                .expect("recognized Gemini path");
            let (model, action) = model_path
                .rsplit_once(':')
                .ok_or_else(|| Failure::invalid("Invalid Gemini model endpoint"))?;
            // This is the public lookup key. Upstream Gemini resource names are validated separately.
            let model = percent_encoding::percent_decode_str(model)
                .decode_utf8()
                .map_err(|_| Failure::invalid("Invalid Gemini model alias"))?;
            if model.trim() != model
                || model.contains(['%', '\\'])
                || model.chars().any(char::is_control)
                || model.split('/').any(|part| matches!(part, "" | "." | ".."))
            {
                return Err(Failure::invalid("Invalid Gemini model alias"));
            }
            let streaming = match action {
                "generateContent" => false,
                "streamGenerateContent" => true,
                _ => {
                    return Err(Failure::new(
                        StatusCode::NOT_FOUND,
                        "not_found",
                        "Unknown endpoint",
                    ));
                }
            };
            (Some(model.into_owned()), streaming)
        } else {
            (None, false)
        };
        if method != Method::POST {
            return Err(Failure::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "POST is required",
            ));
        }
        validate_query(uri, kind, streaming)?;
        Ok(Endpoint {
            kind,
            format,
            workload,
            model,
            streaming,
        })
    }
}

impl Endpoint {
    pub(super) fn decode(&self, value: Value) -> Result<Request, Failure> {
        let result = match (self.format, self.workload) {
            (ChatFormat::OpenAiChat, Workload::Embedding) => {
                openai::decode_embedding(value).map(Request::Embedding)
            }
            (ChatFormat::OpenAiChat, Workload::Chat) => {
                openai::decode_chat(value).map(Request::Chat)
            }
            (ChatFormat::OpenAiResponses, _) => {
                openai::responses::decode_chat(value).map(Request::Chat)
            }
            (ChatFormat::Anthropic, _) => anthropic::decode_chat(value).map(Request::Chat),
            (ChatFormat::Gemini, _) => gemini::decode_chat(
                value,
                self.model.as_deref().expect("Gemini path model"),
                self.streaming,
            )
            .map(Request::Chat),
        };
        result.map_err(|_| Failure::invalid("Invalid or unsupported request"))
    }
}

pub(super) fn credential(kind: ProviderKind, headers: &HeaderMap) -> Result<Option<&str>, Failure> {
    let names = ["authorization", "x-api-key", "x-goog-api-key"];
    let mut supplied = names
        .into_iter()
        .flat_map(|name| headers.get_all(name).iter().map(move |value| (name, value)));
    let Some((name, value)) = supplied.next() else {
        return Ok(None);
    };
    if supplied.next().is_some() {
        return Err(Failure::unauthorized());
    }
    let value = value.to_str().map_err(|_| Failure::unauthorized())?;
    let value = match name {
        "authorization" => {
            let (scheme, secret) = value.split_once(' ').ok_or_else(Failure::unauthorized)?;
            if !scheme.eq_ignore_ascii_case("bearer") {
                return Err(Failure::unauthorized());
            }
            secret
        }
        "x-api-key" if kind == ProviderKind::Anthropic => value,
        "x-goog-api-key" if kind == ProviderKind::Gemini => value,
        _ => return Err(Failure::unauthorized()),
    };
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(Failure::unauthorized());
    }
    Ok(Some(value))
}

pub(super) fn validate_query(
    uri: &Uri,
    kind: ProviderKind,
    streaming: bool,
) -> Result<(), Failure> {
    // Parse percent-encoded query keys too; credentials are accepted only in headers.
    if let Some(query) = uri.query() {
        let url = reqwest::Url::parse(&format!("http://localhost/?{query}"))
            .map_err(|_| Failure::invalid("Invalid query"))?;
        let mut alt = false;
        for (key, value) in url.query_pairs() {
            if key == "key" || key == "api_key" || key == "access_token" {
                return Err(Failure::unauthorized());
            }
            if kind != ProviderKind::Gemini || !streaming || key != "alt" || value != "sse" || alt {
                return Err(Failure::invalid("Unsupported query parameter"));
            }
            alt = true;
        }
    }
    Ok(())
}
