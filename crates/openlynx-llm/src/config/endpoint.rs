use super::{OpenAiApi, ProviderKind};
use crate::{Workload, codec::ChatFormat};
use reqwest::Url;
use serde::{Deserialize, Serialize};

/// A protocol-specific, absolute path on a provider's origin, including its query.
#[derive(Clone, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct EndpointPath(String);

#[derive(Debug, thiserror::Error)]
#[error(
    "api_base must be a complete HTTP(S) endpoint for chat/completions, responses, messages, embeddings, or models/<id>:generateContent"
)]
pub struct InvalidEndpoint;

impl EndpointPath {
    pub fn split_url(raw: &str) -> Result<(String, Self), InvalidEndpoint> {
        let url = Url::parse(raw).map_err(|_| InvalidEndpoint)?;
        let authority = raw
            .split_once("://")
            .and_then(|(_, rest)| rest.split(['/', '?', '#']).next());
        if !matches!(url.scheme(), "http" | "https")
            || url.host().is_none()
            || authority.is_none_or(|s| s.is_empty() || s.contains('@'))
            || url.port() == Some(0)
            || url.fragment().is_some()
            || raw.contains('\\')
            || raw.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(InvalidEndpoint);
        }
        let path = &url[url::Position::BeforePath..];
        Ok((
            url.origin().ascii_serialization(),
            Self::try_from(path.to_owned())?,
        ))
    }

    fn path(&self) -> &str {
        self.0.split_once('?').map_or(&*self.0, |(path, _)| path)
    }

    fn gemini_target(&self) -> Option<(&str, &str)> {
        self.path()
            .strip_suffix(":generateContent")?
            .rsplit_once("/models/")
    }

    /// A catalog URL can specify the model segment from the validated backend binding.
    pub fn uses_backend_model(&self) -> bool {
        matches!(self.gemini_target(), Some((_, "%7Bmodel%7D" | "{model}")))
    }

    pub fn kind(&self) -> ProviderKind {
        if self.path().ends_with("/messages") {
            ProviderKind::Anthropic
        } else if self.gemini_target().is_some() {
            ProviderKind::Gemini
        } else {
            ProviderKind::Openai
        }
    }

    pub fn api(&self) -> Option<OpenAiApi> {
        self.path()
            .ends_with("/responses")
            .then_some(OpenAiApi::Responses)
    }

    pub fn workload(&self) -> Workload {
        if self.path().ends_with("/embeddings") {
            Workload::Embedding
        } else {
            Workload::Chat
        }
    }

    pub(crate) fn format(&self) -> ChatFormat {
        ChatFormat::for_provider(self.kind(), self.api())
    }

    pub(crate) fn resolve(&self, mut origin: Url, model: &str, streaming: bool) -> Url {
        origin.set_query(self.0.split_once('?').map(|(_, query)| query));
        if let Some((prefix, target)) = self.gemini_target() {
            let target = if self.uses_backend_model() {
                model.strip_prefix("models/").unwrap_or(model)
            } else {
                target
            };
            let method = if streaming {
                "streamGenerateContent"
            } else {
                "generateContent"
            };
            origin.set_path(&format!("{prefix}/models/{target}:{method}"));
            if streaming {
                origin.query_pairs_mut().append_pair("alt", "sse");
            }
        } else {
            origin.set_path(self.path());
        }
        origin
    }
}

impl TryFrom<String> for EndpointPath {
    type Error = InvalidEndpoint;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        let endpoint = Self(value);
        if !endpoint.0.starts_with('/')
            || endpoint.0.contains(['#', '\\'])
            || endpoint
                .0
                .chars()
                .any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(InvalidEndpoint);
        }
        if let Some((_, model)) = endpoint.gemini_target() {
            let reserved_query = endpoint.0.split_once('?').is_some_and(|(_, query)| {
                url::form_urlencoded::parse(query.as_bytes()).any(|(name, _)| name == "alt")
            });
            if (!endpoint.uses_backend_model() && !valid_gemini_model(model)) || reserved_query {
                return Err(InvalidEndpoint);
            }
        } else if ![
            "/chat/completions",
            "/responses",
            "/messages",
            "/embeddings",
        ]
        .iter()
        .any(|suffix| endpoint.path().ends_with(suffix))
        {
            return Err(InvalidEndpoint);
        }
        Ok(endpoint)
    }
}

/// A native Gemini backend accepts a model name or the corresponding `models/<name>` resource.
pub fn valid_gemini_upstream_model(model: &str) -> bool {
    valid_gemini_model(model.strip_prefix("models/").unwrap_or(model))
}

fn valid_gemini_model(name: &str) -> bool {
    !matches!(name, "" | "." | "..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

impl From<EndpointPath> for String {
    fn from(path: EndpointPath) -> Self {
        path.0
    }
}
