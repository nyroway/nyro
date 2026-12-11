use super::Failure;
use crate::{
    Request, Workload,
    codec::{anthropic, gemini, openai},
    config::Api,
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
    pub api: Api,
    pub workload: Workload,
    pub(super) model: Option<String>,
    pub(super) streaming: bool,
}

#[derive(Clone, Copy)]
pub(super) enum Route {
    Models,
    Inference(Api),
    Unknown,
}

impl Route {
    pub(super) fn identify(path: &str) -> Self {
        match path {
            paths::MODELS => Self::Models,
            paths::CHAT_COMPLETIONS => Self::Inference(Api::ChatCompletions),
            paths::RESPONSES => Self::Inference(Api::Responses),
            paths::EMBEDDINGS => Self::Inference(Api::Embeddings),
            paths::MESSAGES => Self::Inference(Api::Messages),
            path if path.starts_with("/v1beta/models/") || path.starts_with("/v1/models/") => {
                Self::Inference(Api::GenerateContent)
            }
            _ => Self::Unknown,
        }
    }

    pub(super) fn protocol(self) -> &'static str {
        match self {
            Self::Models => "models",
            Self::Inference(api) => api.as_str(),
            Self::Unknown => "unknown",
        }
    }

    pub(super) fn api(self) -> Option<Api> {
        match self {
            Self::Inference(api) => Some(api),
            _ => None,
        }
    }

    pub(super) fn parse(self, uri: &Uri, method: &Method) -> Result<Endpoint, Failure> {
        let Self::Inference(api) = self else {
            return Err(Failure::new(
                StatusCode::NOT_FOUND,
                "not_found",
                "Unknown endpoint",
            ));
        };
        let workload = api.workload();
        let (model, streaming) = if api == Api::GenerateContent {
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
        validate_query(uri, Some(api), streaming)?;
        Ok(Endpoint {
            api,
            workload,
            model,
            streaming,
        })
    }
}

impl Endpoint {
    pub(super) fn decode(&self, value: Value) -> Result<Request, Failure> {
        let result = match self.api {
            Api::Embeddings => openai::decode_embedding(value).map(Request::Embedding),
            Api::ChatCompletions => openai::decode_chat(value).map(Request::Chat),
            Api::Responses => openai::responses::decode_chat(value).map(Request::Chat),
            Api::Messages => anthropic::decode_chat(value).map(Request::Chat),
            Api::GenerateContent => gemini::decode_chat(
                value,
                self.model.as_deref().expect("Gemini path model"),
                self.streaming,
            )
            .map(Request::Chat),
        };
        result.map_err(|_| Failure::invalid("Invalid or unsupported request"))
    }
}

pub(super) fn credential(api: Option<Api>, headers: &HeaderMap) -> Result<Option<&str>, Failure> {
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
        "x-api-key" if api == Some(Api::Messages) => value,
        "x-goog-api-key" if api == Some(Api::GenerateContent) => value,
        _ => return Err(Failure::unauthorized()),
    };
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(Failure::unauthorized());
    }
    Ok(Some(value))
}

pub(super) fn validate_query(uri: &Uri, api: Option<Api>, streaming: bool) -> Result<(), Failure> {
    // Parse percent-encoded query keys too; credentials are accepted only in headers.
    if let Some(query) = uri.query() {
        let url = reqwest::Url::parse(&format!("http://localhost/?{query}"))
            .map_err(|_| Failure::invalid("Invalid query"))?;
        let mut alt = false;
        for (key, value) in url.query_pairs() {
            if key == "key" || key == "api_key" || key == "access_token" {
                return Err(Failure::unauthorized());
            }
            if api != Some(Api::GenerateContent)
                || !streaming
                || key != "alt"
                || value != "sse"
                || alt
            {
                return Err(Failure::invalid("Unsupported query parameter"));
            }
            alt = true;
        }
    }
    Ok(())
}
