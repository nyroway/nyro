//! Offline provider catalog. Model IDs are suggestions, never an allowlist.

pub mod catalog;
pub mod providers;

pub use providers::PROVIDERS;

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Deserialize, serde::Serialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum Api {
    ChatCompletions,
    Responses,
    Messages,
    GenerateContent,
    Embeddings,
}

impl Api {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ChatCompletions => "chat-completions",
            Self::Responses => "responses",
            Self::Messages => "messages",
            Self::GenerateContent => "generate-content",
            Self::Embeddings => "embeddings",
        }
    }

    pub const fn endpoint_suffix(self) -> &'static str {
        match self {
            Self::ChatCompletions => "/chat/completions",
            Self::Responses => "/responses",
            Self::Messages => "/messages",
            Self::GenerateContent => "/models/{model}:generateContent",
            Self::Embeddings => "/embeddings",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "chat-completions" => Some(Self::ChatCompletions),
            "responses" => Some(Self::Responses),
            "messages" => Some(Self::Messages),
            "generate-content" => Some(Self::GenerateContent),
            "embeddings" => Some(Self::Embeddings),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelType {
    #[default]
    Chat,
    Embedding,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProviderEndpoint {
    pub api: Api,
    pub url: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelInfo {
    pub id: &'static str,
    pub r#type: ModelType,
    pub apis: &'static [Api],
    pub context: Option<u64>,
    pub output: Option<u64>,
    pub reasoning: bool,
    pub tools: bool,
    pub vision: bool,
}

pub struct Provider {
    pub id: &'static str,
    pub name: &'static str,
    pub doc: Option<&'static str>,
    pub key_env: Option<&'static str>,
    pub models: &'static [ModelInfo],
    /// The first endpoint for each workload is the fallback for protocol conversion.
    pub endpoints: &'static [ProviderEndpoint],
    pub auth: Auth,
}

impl Provider {
    pub fn endpoint_urls(&self) -> Vec<&'static str> {
        self.endpoints.iter().map(|endpoint| endpoint.url).collect()
    }
}

#[derive(Clone, Copy)]
pub enum Auth {
    /// Use the credential header specified by the selected wire protocol.
    Protocol,
    /// Use Authorization: Bearer for every wire API on this provider.
    Bearer,
}

pub fn find(id: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().copied().find(|provider| provider.id == id)
}
