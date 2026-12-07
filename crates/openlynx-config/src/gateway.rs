//! Personal gateway resources. Only the YAML loader interprets environment references.
use anyhow::{Context, Result, bail, ensure};
use openlynx_authn::KeyAuth;
use openlynx_llm::{
    config as llm,
    runtime::{Options, Policies},
};
use openlynx_mcp::config as mcp;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

pub const MAX_CONFIG_BYTES: usize = 1024 * 1024;
const MAX_RESOURCE_ID_BYTES: usize = 2048;
const LOCAL_SUBJECT: &str = "local";
const DEFAULT_UPSTREAM_KEY_ENV: &str = "OPENLYNX_API_KEY";

/// Validated settings for the gateway runtimes.
pub struct Compiled {
    pub llm: llm::Config,
    pub llm_policies: Policies,
    pub options: Options,
    pub mcp: mcp::Config,
    pub keys: KeyAuth,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    providers: Vec<Provider>,
    #[serde(default)]
    models: Vec<Model>,
    #[serde(default)]
    mcps: Vec<Mcp>,
    #[serde(default)]
    keys: Vec<ClientKey>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provider {
    pub id: String,
    pub api_key: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
    pub id: String,
    pub api_base: Option<String>,
    pub api_key: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mcp {
    pub id: String,
    pub url: String,
    pub api_key: Option<String>,
    pub allowed_tools: Vec<String>,
}

/// Private database snapshot. All resource values, including client keys, are literal.
#[derive(Clone, Default, Serialize)]
pub struct StoredConfig {
    pub providers: Vec<Provider>,
    pub models: Vec<Model>,
    pub mcps: Vec<Mcp>,
    pub keys: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClientKey {
    id: String,
    key: String,
}

#[derive(Debug, thiserror::Error)]
#[error("duplicate public model name: {0}")]
struct DuplicateModelName(String);

impl Config {
    /// Build the same resources as a one-model YAML file, using the catalog's credential variable.
    pub fn from_model(
        id: String,
        api_base: Option<String>,
        lookup: impl FnOnce(&str) -> Option<String>,
    ) -> Result<Self> {
        let (namespace, _) = model_id(&id)?;
        let (providers, api_key) = if namespace == "openlynx" {
            ensure!(api_base.is_some(), "custom model requires --api-base");
            (
                Vec::new(),
                Some(required_env(DEFAULT_UPSTREAM_KEY_ENV, lookup)?),
            )
        } else {
            let provider =
                openlynx_provider::find(namespace).context("unknown built-in provider")?;
            ensure!(
                api_base.is_none(),
                "--api-base is only available for custom models"
            );
            let key = required_env(provider.key_env.unwrap_or(DEFAULT_UPSTREAM_KEY_ENV), lookup)?;
            (
                vec![Provider {
                    id: namespace.to_owned(),
                    api_key: key,
                }],
                None,
            )
        };
        Ok(Self {
            providers,
            models: vec![Model {
                id,
                api_base,
                api_key,
            }],
            mcps: Vec::new(),
            keys: Vec::new(),
        })
    }

    pub fn from_yaml(yaml: &str) -> Result<Self> {
        Self::from_yaml_with(yaml, |name| std::env::var(name).ok())
    }

    pub fn from_yaml_with(yaml: &str, lookup: impl Fn(&str) -> Option<String>) -> Result<Self> {
        ensure!(
            yaml.len() <= MAX_CONFIG_BYTES,
            "configuration exceeds size limit"
        );
        let mut value: serde_yaml::Value =
            serde_yaml::from_str(yaml).map_err(|e| match e.location() {
                Some(location) => anyhow::anyhow!(
                    "invalid YAML at line {}, column {}",
                    location.line(),
                    location.column()
                ),
                None => anyhow::anyhow!("invalid YAML"),
            })?;
        expand(&mut value, &lookup, &mut 0)?;
        serde_path_to_error::deserialize(value).map_err(|error| {
            // Serde's raw type errors can contain an entire credential or a query string.
            let detail = error.inner().to_string();
            let reason = if let Some(field) = detail
                .strip_prefix("missing field `")
                .and_then(|s| s.strip_suffix('`'))
            {
                format!("missing field `{field}`")
            } else if detail.starts_with("unknown field") {
                "unknown field".into()
            } else {
                "unexpected value type".into()
            };
            anyhow::anyhow!("gateway configuration at {}: {reason}", error.path())
        })
    }

    pub fn compile(self, default_key: impl FnOnce() -> Result<String>) -> Result<Compiled> {
        ensure!(
            !self.models.is_empty() || !self.mcps.is_empty(),
            "at least one model or MCP service is required"
        );
        compile_resources(&self.providers, &self.models, &self.mcps, || {
            let mut keys = self.keys;
            if keys.is_empty() {
                keys.push(ClientKey {
                    id: "default".into(),
                    key: default_key()?,
                });
            }
            compile_keys(keys.iter().map(|entry| (&entry.id, &entry.key)))
        })
    }
}

impl StoredConfig {
    /// Bound the compact JSON representation, including credentials.
    pub fn check_size(&self) -> Result<()> {
        serde_json::to_writer(SizeBudget(MAX_CONFIG_BYTES), self)
            .context("stored configuration exceeds size limit")
    }

    pub fn compile(&self) -> Result<Compiled> {
        self.check_size()?;
        let mut ids = self
            .providers
            .iter()
            .map(|p| &p.id)
            .chain(self.models.iter().map(|m| &m.id))
            .chain(self.mcps.iter().map(|m| &m.id))
            .chain(self.keys.keys());
        ensure!(
            ids.all(|id| (1..=MAX_RESOURCE_ID_BYTES).contains(&id.len())
                && !matches!(id.as_str(), "." | "..")
                && !id.chars().any(char::is_control)),
            "Resource id must be URL-addressable and at most 2048 bytes."
        );
        compile_resources(&self.providers, &self.models, &self.mcps, || {
            compile_keys(self.keys.iter())
        })
    }

    /// Compile a proposed edit, returning only static validation messages safe for an API response.
    pub fn compile_for_console(&self) -> Result<Compiled, &'static str> {
        self.compile().map_err(|error| {
            // Formatted errors can include submitted identifiers and upstream URLs.
            if let Some(&message) = error.downcast_ref::<&'static str>() {
                return message;
            }
            if error.is::<DuplicateModelName>() {
                return "duplicate public model name";
            }
            if error.is::<llm::InvalidEndpoint>() {
                return "api_base must be a complete HTTP(S) URL for a supported model endpoint";
            }
            if let Some(mcp::ConfigError(message)) = error.downcast_ref::<mcp::ConfigError>() {
                return *message;
            }
            match error.downcast_ref::<llm::ConfigError>() {
                Some(llm::ConfigError::InvalidGeminiModel { .. }) => {
                    "invalid Gemini upstream model name"
                }
                Some(llm::ConfigError::InvalidProviderKeyCredential { .. }) => {
                    "invalid upstream api_key"
                }
                Some(
                    llm::ConfigError::InvalidProviderUrl { .. }
                    | llm::ConfigError::InvalidProviderApi { .. },
                ) => "invalid or unsupported api_base",
                _ => "invalid model or provider configuration",
            }
        })
    }
}

struct SizeBudget(usize);

impl io::Write for SizeBudget {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0 = self
            .0
            .checked_sub(buf.len())
            .ok_or(io::ErrorKind::FileTooLarge)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub fn validate_client_key(key: &str) -> Result<()> {
    ensure!(
        !key.is_empty() && key.bytes().all(|b| b.is_ascii_graphic()),
        "invalid client key"
    );
    Ok(())
}

fn compile_keys<'a>(keys: impl Iterator<Item = (&'a String, &'a String)>) -> Result<KeyAuth> {
    let mut digests = Vec::new();
    for (id, key) in keys {
        ensure!(!id.trim().is_empty(), "invalid client key");
        validate_client_key(key)?;
        digests.push((id.clone(), openlynx_authn::key_digest(key)));
    }
    ensure!(!digests.is_empty(), "at least one client key is required");
    KeyAuth::for_digests(LOCAL_SUBJECT, digests).context("invalid or duplicate client keys")
}

fn compile_resources(
    providers: &[Provider],
    models: &[Model],
    mcps: &[Mcp],
    keys: impl FnOnce() -> Result<KeyAuth>,
) -> Result<Compiled> {
    let mut config = llm::Config::default();
    for provider in providers {
        let definition =
            openlynx_provider::find(&provider.id).context("unknown built-in provider")?;
        ensure!(
            !config.providers.contains_key(&provider.id),
            "duplicate provider ID"
        );
        config.providers.insert(
            provider.id.clone(),
            upstream(
                definition.endpoints,
                &provider.api_key,
                Some(definition.auth),
            )?,
        );
    }
    for model in models {
        let (namespace, name) = model_id(&model.id)?;
        ensure!(
            !config.models.contains_key(name),
            DuplicateModelName(name.to_owned())
        );
        let binding = if namespace == "openlynx" {
            let url = model
                .api_base
                .as_deref()
                .context("custom model requires api_base")?;
            let key = model
                .api_key
                .as_deref()
                .context("custom model requires api_key")?;
            let binding = format!("model/{name}");
            config
                .providers
                .insert(binding.clone(), upstream(&[url], key, None)?);
            binding
        } else {
            ensure!(
                model.api_base.is_none() && model.api_key.is_none(),
                "configure built-in provider credentials under providers"
            );
            ensure!(
                config.providers.contains_key(namespace),
                "model references an undeclared provider"
            );
            namespace.to_owned()
        };
        let workloads: BTreeSet<_> = config.providers[&binding]
            .endpoints
            .iter()
            .map(llm::EndpointPath::workload)
            .collect();
        config.models.insert(
            name.into(),
            llm::Model {
                strategy: Default::default(),
                backends: vec![llm::Backend {
                    id: binding.clone(),
                    provider: binding,
                    upstream_model: name.into(),
                    weight: 1,
                    priority: 0,
                }],
                max_attempts: 1,
                health: None,
                workloads: workloads.into_iter().collect(),
                allow_anonymous: false,
                subjects: BTreeSet::from([LOCAL_SUBJECT.into()]),
            },
        );
    }
    config.validate()?;
    let mut mcp = mcp::Config::default();
    for service in mcps {
        ensure!(
            !mcp.servers.contains_key(&service.id),
            "duplicate MCP service ID"
        );
        mcp.servers.insert(
            service.id.clone(),
            mcp::Server {
                transport: mcp::Transport::Http,
                url: service.url.clone(),
                bearer_token: service.api_key.clone(),
                auth: None,
                subjects: vec![LOCAL_SUBJECT.into()],
                allowed_tools: service.allowed_tools.clone(),
            },
        );
    }
    mcp.validate()?;
    Ok(Compiled {
        llm: config,
        keys: keys()?,
        llm_policies: Policies {
            require_client_key: true,
            ..Default::default()
        },
        options: Default::default(),
        mcp,
    })
}

fn model_id(id: &str) -> Result<(&str, &str)> {
    let (namespace, name) = id.split_once('/').unwrap_or(("openlynx", id));
    ensure!(
        !namespace.is_empty()
            && !name.trim().is_empty()
            && name.trim() == name
            && !name.chars().any(char::is_control),
        "invalid model ID"
    );
    Ok((namespace, name))
}

/// Check a validated catalog suggestion against the console ID limit and the provider's model path.
pub fn accepts_catalog_model(provider: &str, model: &str) -> bool {
    provider.len() + 1 + model.len() <= MAX_RESOURCE_ID_BYTES
        && (provider != "google" || llm::valid_gemini_upstream_model(model))
}

fn required_env(name: &str, lookup: impl FnOnce(&str) -> Option<String>) -> Result<String> {
    lookup(name)
        .filter(|v| !v.is_empty())
        .with_context(|| format!("missing or empty environment variable {name}"))
}

fn upstream(
    urls: &[&str],
    key: &str,
    catalog_auth: Option<openlynx_provider::Auth>,
) -> Result<llm::Provider> {
    ensure!(
        !key.is_empty() && key.bytes().all(|b| b.is_ascii_graphic()),
        "invalid upstream api_key"
    );
    let mut urls = urls.iter();
    let (origin, first) =
        llm::EndpointPath::split_url(urls.next().context("provider requires an endpoint")?)?;
    ensure!(
        catalog_auth.is_some() || !first.uses_backend_model(),
        "custom Gemini api_base must name an upstream model"
    );
    let kind = first.kind();
    let api = first.api();
    let mut endpoints = vec![first];
    for url in urls {
        let (other_origin, path) = llm::EndpointPath::split_url(url)?;
        ensure!(
            origin == other_origin,
            "provider endpoints must share an origin"
        );
        endpoints.push(path);
    }
    let (api_key, auth) = match catalog_auth {
        Some(openlynx_provider::Auth::Bearer) => {
            use openlynx_authn::outbound::{KeyAuth, Kind, Location};
            (
                None,
                Some(KeyAuth {
                    kind: Kind::KeyAuth,
                    location: Location::Header,
                    name: "authorization".into(),
                    prefix: Some("Bearer".into()),
                    secret: key.to_owned(),
                }),
            )
        }
        _ => (Some(key.to_owned()), None),
    };
    Ok(llm::Provider {
        kind,
        api,
        native_chat: true,
        base_url: origin,
        endpoints,
        api_key,
        auth,
        transport: Default::default(),
    })
}

fn expand(
    value: &mut serde_yaml::Value,
    lookup: &impl Fn(&str) -> Option<String>,
    bytes: &mut usize,
) -> Result<()> {
    use serde_yaml::Value;
    match value {
        Value::String(text) => {
            if let Some(name) = text.strip_prefix("env.") {
                ensure!(
                    !name.is_empty()
                        && name.bytes().enumerate().all(|(i, b)| b == b'_'
                            || b.is_ascii_alphabetic()
                            || (i > 0 && b.is_ascii_digit())),
                    "invalid environment variable reference"
                );
                *text = required_env(name, lookup)?;
            }
            *bytes = bytes.saturating_add(text.len());
            ensure!(
                *bytes <= MAX_CONFIG_BYTES,
                "expanded configuration exceeds size limit"
            );
        }
        Value::Sequence(items) => {
            for item in items {
                expand(item, lookup, bytes)?;
            }
        }
        Value::Mapping(items) => {
            for item in items.values_mut() {
                expand(item, lookup, bytes)?;
            }
        }
        Value::Tagged(_) => bail!("YAML tags are not supported"),
        Value::Null => bail!("expected a value; omit optional fields or use an empty list"),
        _ => {}
    }
    Ok(())
}
