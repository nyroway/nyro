//! Personal gateway resources. Only the YAML loader interprets environment references.
use crate::compile::Compiled;
use anyhow::{Context, Result, bail, ensure};
use nyro_authn::{KeyAuth, KeyCredential};
use nyro_llm::{config as llm, runtime::Policies};
use nyro_mcp::config as mcp;
use serde::Deserialize;
use std::collections::BTreeSet;

pub const MAX_CONFIG_BYTES: usize = 1024 * 1024;
const LOCAL_SUBJECT: &str = "local";
const DEFAULT_UPSTREAM_KEY_ENV: &str = "OPENLYNX_API_KEY";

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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Provider {
    id: String,
    api_key: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Model {
    id: String,
    api_base: Option<String>,
    api_key: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mcp {
    id: String,
    url: String,
    api_key: Option<String>,
    allowed_tools: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClientKey {
    id: String,
    key: String,
}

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
            let provider = nyro_provider::find(namespace).context("unknown built-in provider")?;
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
        let mut config = llm::Config::default();
        for provider in self.providers {
            let definition =
                nyro_provider::find(&provider.id).context("unknown built-in provider")?;
            ensure!(
                !config.providers.contains_key(&provider.id),
                "duplicate provider ID"
            );
            config.providers.insert(
                provider.id,
                upstream(
                    definition.endpoints,
                    provider.api_key,
                    Some(definition.auth),
                )?,
            );
        }
        for model in self.models {
            let (namespace, name) = model_id(&model.id)?;
            ensure!(
                !config.models.contains_key(name),
                "duplicate public model name: {name}"
            );
            let binding = if namespace == "openlynx" {
                let url = model.api_base.context("custom model requires api_base")?;
                let key = model.api_key.context("custom model requires api_key")?;
                let binding = format!("model/{name}");
                config
                    .providers
                    .insert(binding.clone(), upstream(&[&url], key, None)?);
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
        for service in self.mcps {
            ensure!(
                !mcp.servers.contains_key(&service.id),
                "duplicate MCP service ID"
            );
            mcp.servers.insert(
                service.id,
                mcp::Server {
                    transport: mcp::Transport::Http,
                    url: service.url,
                    bearer_token: service.api_key,
                    auth: None,
                    subjects: vec![LOCAL_SUBJECT.into()],
                    allowed_tools: service.allowed_tools,
                },
            );
        }
        mcp.validate()?;
        let mut keys = self.keys;
        if keys.is_empty() {
            keys.push(ClientKey {
                id: "default".into(),
                key: default_key()?,
            });
        }
        let credentials = keys
            .into_iter()
            .map(|entry| {
                ensure!(
                    !entry.id.trim().is_empty()
                        && !entry.key.is_empty()
                        && entry.key.bytes().all(|b| b.is_ascii_graphic()),
                    "invalid client key"
                );
                Ok((
                    LOCAL_SUBJECT.into(),
                    KeyCredential {
                        id: entry.id,
                        secret: entry.key,
                        enabled: true,
                        expires_at: None,
                    },
                ))
            })
            .collect::<Result<_>>()?;
        Ok(Compiled {
            llm: config,
            keys: KeyAuth::for_subjects(credentials).context("invalid or duplicate client keys")?,
            llm_policies: Policies {
                require_client_key: true,
                ..Default::default()
            },
            options: Default::default(),
            mcp,
            mcp_policies: Default::default(),
        })
    }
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

fn required_env(name: &str, lookup: impl FnOnce(&str) -> Option<String>) -> Result<String> {
    lookup(name)
        .filter(|v| !v.is_empty())
        .with_context(|| format!("missing or empty environment variable {name}"))
}

fn upstream(
    urls: &[&str],
    key: String,
    catalog_auth: Option<nyro_provider::Auth>,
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
        Some(nyro_provider::Auth::Bearer) => {
            use nyro_authn::outbound::{KeyAuth, Kind, Location};
            (
                None,
                Some(KeyAuth {
                    kind: Kind::KeyAuth,
                    location: Location::Header,
                    name: "authorization".into(),
                    prefix: Some("Bearer".into()),
                    secret: key,
                }),
            )
        }
        _ => (Some(key), None),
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
