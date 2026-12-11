use crate::Workload;
use reqwest::{Url, header::HeaderValue};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};
use thiserror::Error;

mod endpoint;
pub use endpoint::{EndpointPath, InvalidEndpoint, valid_gemini_upstream_model};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub providers: BTreeMap<String, Provider>,
    #[serde(default)]
    pub models: BTreeMap<String, Model>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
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

    pub const fn workload(self) -> Workload {
        match self {
            Self::Embeddings => Workload::Embedding,
            Self::ChatCompletions | Self::Responses | Self::Messages | Self::GenerateContent => {
                Workload::Chat
            }
        }
    }

    pub(crate) const fn chat_format(self) -> Option<crate::codec::ChatFormat> {
        use crate::codec::ChatFormat;
        match self {
            Self::ChatCompletions => Some(ChatFormat::ChatCompletions),
            Self::Responses => Some(ChatFormat::Responses),
            Self::Messages => Some(ChatFormat::Messages),
            Self::GenerateContent => Some(ChatFormat::GenerateContent),
            Self::Embeddings => None,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provider {
    /// Preserve native JSON for matching OpenAI Chat/Responses, Anthropic Messages or Gemini endpoints.
    #[serde(default)]
    pub native_chat: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api: Option<Api>,
    pub base_url: String,
    /// Explicit protocol paths on this origin. The first for each workload is its conversion fallback.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub endpoints: Vec<EndpointPath>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<openlynx_authn::outbound::KeyAuth>,
    #[serde(default)]
    pub transport: Transport,
}

impl std::fmt::Debug for Provider {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Provider")
            .field("native_chat", &self.native_chat)
            .field("api", &self.api)
            .field("transport", &self.transport)
            .field("base_url", &"<configured>")
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

/// Explicit Provider egress; defaults never consult system proxy settings.
#[derive(Clone, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transport {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub proxy_url: Option<String>,
    #[serde(default, deserialize_with = "boolean")]
    pub http1_only: bool,
}

impl std::fmt::Debug for Transport {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Transport")
            .field("proxy_url", &self.proxy_url.as_ref().map(|_| "[REDACTED]"))
            .field("http1_only", &self.http1_only)
            .finish()
    }
}

impl Transport {
    pub(crate) fn proxy(&self) -> Result<Option<Url>, ()> {
        self.proxy_url
            .as_ref()
            .map(|raw| {
                let url = Url::parse(raw).map_err(|_| ())?;
                let authority = raw
                    .split_once("://")
                    .map(|(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or_default());
                if !matches!(url.scheme(), "http" | "https")
                    || url.host_str().is_none()
                    || authority.is_none_or(str::is_empty)
                    || raw.chars().any(|c| c.is_whitespace() || c.is_control())
                    || url.port() == Some(0)
                    || url.path() != "/"
                    || url.query().is_some()
                    || url.fragment().is_some()
                {
                    return Err(());
                }
                Ok(url)
            })
            .transpose()
    }
}

/// Selection within the lowest eligible priority; zero weight always disables a backend.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Strategy {
    #[default]
    Weighted,
    WeightedRoundrobin,
    LeastRecent,
    Latency,
}

#[derive(Clone, Debug, Serialize)]
pub struct Model {
    pub strategy: Strategy,
    pub backends: Vec<Backend>,
    pub max_attempts: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub health: Option<HealthConfig>,
    pub workloads: Vec<Workload>,
    pub allow_anonymous: bool,
    pub subjects: BTreeSet<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Backend {
    pub id: String,
    pub provider: String,
    pub upstream_model: String,
    #[serde(default = "default_weight")]
    pub weight: u32,
    #[serde(default)]
    pub priority: u32,
}

#[derive(Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HealthConfig {
    pub failure_threshold: u32,
    pub cooldown_ms: u64,
}

impl Default for HealthConfig {
    fn default() -> Self {
        Self {
            failure_threshold: 3,
            cooldown_ms: 30_000,
        }
    }
}

const fn default_max_attempts() -> u32 {
    1
}

const fn default_weight() -> u32 {
    100
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawModel {
    #[serde(default)]
    strategy: Strategy,
    #[serde(default = "default_max_attempts")]
    max_attempts: u32,
    #[serde(default)]
    health: Option<HealthConfig>,
    #[serde(default, deserialize_with = "present")]
    backends: Option<Vec<Backend>>,
    #[serde(default, deserialize_with = "present")]
    provider: Option<String>,
    #[serde(default, deserialize_with = "present")]
    upstream_model: Option<String>,
    workloads: Vec<Workload>,
    #[serde(default)]
    allow_anonymous: bool,
    #[serde(default)]
    subjects: BTreeSet<String>,
}

// Missing fields are allowed here; explicitly null fields are not.
fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

impl<'de> Deserialize<'de> for Model {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawModel::deserialize(deserializer)?;
        let backends = match (raw.backends, raw.provider, raw.upstream_model) {
            (Some(backends), None, None) => backends,
            (None, Some(provider), Some(upstream_model)) => vec![Backend {
                id: "default".into(),
                provider,
                upstream_model,
                weight: default_weight(),
                priority: 0,
            }],
            _ => {
                return Err(serde::de::Error::custom(
                    "model must define either backends or provider and upstream_model",
                ));
            }
        };
        Ok(Self {
            backends,
            strategy: raw.strategy,
            max_attempts: raw.max_attempts,
            health: raw.health,
            workloads: raw.workloads,
            allow_anonymous: raw.allow_anonymous,
            subjects: raw.subjects,
        })
    }
}

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("provider ID must not be empty")]
    EmptyProviderId,
    #[error("provider `{provider}` has an invalid base URL")]
    InvalidProviderUrl { provider: String },
    #[error("provider `{provider}` has invalid transport settings")]
    InvalidProviderTransport { provider: String },
    #[error("provider `{provider}` has an invalid API key")]
    InvalidProviderKeyCredential { provider: String },
    #[error("provider `{provider}` declares an API selector outside the OpenAI family")]
    InvalidProviderApi { provider: String },
    #[error("model ID must not be empty")]
    EmptyModelId,
    #[error("model `{model}` max_attempts must be greater than zero")]
    InvalidMaxAttempts { model: String },
    #[error("model `{model}` health policy requires positive bounds and a representable cooldown")]
    InvalidHealth { model: String },
    #[error("model `{model}` must define at least one backend")]
    NoBackends { model: String },
    #[error("model `{model}` has an empty backend ID")]
    EmptyBackendId { model: String },
    #[error("model `{model}` contains duplicate backend ID `{backend}`")]
    DuplicateBackendId { model: String, backend: String },
    #[error("model `{model}` must have a positive total backend weight within u64 bounds")]
    InvalidBackendWeight { model: String },
    #[error("model `{model}` references unknown provider `{provider}`")]
    UnknownProvider { model: String, provider: String },
    #[error("model `{model}` must define an upstream model")]
    EmptyUpstreamModel { model: String },
    #[error("model `{model}` must define at least one workload")]
    NoWorkloads { model: String },
    #[error("model `{model}` contains duplicate workloads")]
    DuplicateWorkload { model: String },
    #[error("model `{model}` declares a workload unsupported by its provider")]
    UnsupportedWorkload { model: String },
    #[error("model `{model}` has an invalid Gemini upstream model name")]
    InvalidGeminiModel { model: String },
}

impl Config {
    pub fn validate(&self) -> Result<(), ConfigError> {
        for (id, provider) in &self.providers {
            if id.trim().is_empty() {
                return Err(ConfigError::EmptyProviderId);
            }
            provider
                .transport
                .proxy()
                .map_err(|_| ConfigError::InvalidProviderTransport {
                    provider: id.clone(),
                })?;
            if provider.endpoints.is_empty() && provider.api.is_none() {
                return Err(ConfigError::InvalidProviderApi {
                    provider: id.clone(),
                });
            }
            if let Some(first) = provider.endpoints.first()
                && (provider.api.is_some_and(|api| api != first.api())
                    || provider.endpoints.iter().enumerate().any(|(i, path)| {
                        provider.endpoints[..i]
                            .iter()
                            .any(|other| other.api() == path.api())
                    }))
            {
                return Err(ConfigError::InvalidProviderApi {
                    provider: id.clone(),
                });
            }
            let url =
                Url::parse(&provider.base_url).map_err(|_| ConfigError::InvalidProviderUrl {
                    provider: id.clone(),
                })?;
            let authority = provider
                .base_url
                .split_once("://")
                .map(|(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or_default());
            if !matches!(url.scheme(), "http" | "https")
                || url.host_str().is_none()
                || authority.is_none_or(|authority| authority.contains('@'))
                || !url.username().is_empty()
                || url.password().is_some()
                || url.query().is_some()
                || url.fragment().is_some()
            {
                return Err(ConfigError::InvalidProviderUrl {
                    provider: id.clone(),
                });
            }
            if provider
                .auth
                .as_ref()
                .is_some_and(|auth| auth.validate().is_err())
                || (provider.auth.is_some() && provider.api_key.is_some())
            {
                return Err(ConfigError::InvalidProviderKeyCredential {
                    provider: id.clone(),
                });
            }
            if let Some(api_key) = &provider.api_key
                && (api_key.is_empty() || HeaderValue::try_from(api_key).is_err())
            {
                return Err(ConfigError::InvalidProviderKeyCredential {
                    provider: id.clone(),
                });
            }
        }

        for (id, model) in &self.models {
            if id.trim().is_empty() {
                return Err(ConfigError::EmptyModelId);
            }
            if model.max_attempts == 0 {
                return Err(ConfigError::InvalidMaxAttempts { model: id.clone() });
            }
            if model.health.as_ref().is_some_and(|health| {
                health.failure_threshold == 0
                    || health.cooldown_ms == 0
                    || Instant::now()
                        .checked_add(Duration::from_millis(health.cooldown_ms))
                        .is_none()
            }) {
                return Err(ConfigError::InvalidHealth { model: id.clone() });
            }
            if model.backends.is_empty() {
                return Err(ConfigError::NoBackends { model: id.clone() });
            }
            let mut backend_ids = BTreeSet::new();
            let mut total_weight = 0u64;
            for backend in &model.backends {
                if backend.id.trim().is_empty() {
                    return Err(ConfigError::EmptyBackendId { model: id.clone() });
                }
                if !backend_ids.insert(&backend.id) {
                    return Err(ConfigError::DuplicateBackendId {
                        model: id.clone(),
                        backend: backend.id.clone(),
                    });
                }
                total_weight = total_weight
                    .checked_add(u64::from(backend.weight))
                    .ok_or_else(|| ConfigError::InvalidBackendWeight { model: id.clone() })?;
                let provider = self.providers.get(&backend.provider).ok_or_else(|| {
                    ConfigError::UnknownProvider {
                        model: id.clone(),
                        provider: backend.provider.clone(),
                    }
                })?;
                if backend.upstream_model.trim().is_empty() {
                    return Err(ConfigError::EmptyUpstreamModel { model: id.clone() });
                }
                let supports = |workload| {
                    if let Some(api) = provider.api.filter(|_| provider.endpoints.is_empty()) {
                        api.workload() == workload
                    } else {
                        provider
                            .endpoints
                            .iter()
                            .any(|path| path.workload() == workload)
                    }
                };
                if !model.workloads.iter().copied().all(supports) {
                    return Err(ConfigError::UnsupportedWorkload { model: id.clone() });
                }
                let needs_gemini_name = (provider.endpoints.is_empty()
                    && provider.api == Some(Api::GenerateContent))
                    || provider
                        .endpoints
                        .iter()
                        .any(EndpointPath::uses_backend_model);
                if needs_gemini_name && !valid_gemini_upstream_model(&backend.upstream_model) {
                    return Err(ConfigError::InvalidGeminiModel { model: id.clone() });
                }
            }
            if total_weight == 0 {
                return Err(ConfigError::InvalidBackendWeight { model: id.clone() });
            }
            if model.workloads.is_empty() {
                return Err(ConfigError::NoWorkloads { model: id.clone() });
            }
            let mut workloads = BTreeSet::new();
            if !model
                .workloads
                .iter()
                .all(|workload| workloads.insert(*workload))
            {
                return Err(ConfigError::DuplicateWorkload { model: id.clone() });
            }
        }

        Ok(())
    }
}

impl From<Strategy> for openlynx_balance::Strategy {
    fn from(value: Strategy) -> Self {
        match value {
            Strategy::Weighted => Self::WeightedRandom,
            Strategy::WeightedRoundrobin => Self::WeightedRoundrobin,
            Strategy::LeastRecent => Self::LeastRecent,
            Strategy::Latency => Self::LatencyAware,
        }
    }
}

fn boolean<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Input {
        Bool(bool),
        Text(String),
    }
    match Input::deserialize(d)? {
        Input::Bool(b) => Ok(b),
        Input::Text(s) => s
            .parse()
            .map_err(|_| serde::de::Error::custom("invalid boolean")),
    }
}
