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
    "api_base must be a complete HTTP(S) endpoint ending in /chat/completions, /responses, /messages, or /embeddings"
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

    pub fn kind(&self) -> ProviderKind {
        if self.path().ends_with("/messages") {
            ProviderKind::Anthropic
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

    pub(crate) fn resolve(&self, mut origin: Url) -> Url {
        origin.set_path(self.path());
        origin.set_query(self.0.split_once('?').map(|(_, query)| query));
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
            || ![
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

impl From<EndpointPath> for String {
    fn from(path: EndpointPath) -> Self {
        path.0
    }
}
