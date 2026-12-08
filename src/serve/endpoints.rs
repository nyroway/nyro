use anyhow::Context;
use axum::{
    Json, Router,
    extract::{Request, State},
    http::{StatusCode, Uri, header, uri::Authority},
    response::{IntoResponse, Response},
    routing::get,
};
use openlynx_config::gateway::Compiled;
use openlynx_llm::{Workload, runtime::paths};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    io::{self, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Arc,
};

const MCP: &str = "/mcp/{id}";

#[derive(Serialize)]
struct Endpoint {
    path: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream: Option<&'static str>,
}

impl Endpoint {
    fn at(path: &'static str) -> Self {
        Self { path, stream: None }
    }
}

type Protocols = BTreeMap<&'static str, Endpoint>;

fn protocols(workload: Workload) -> Protocols {
    match workload {
        Workload::Chat => Protocols::from([
            ("chat-completions", Endpoint::at(paths::CHAT_COMPLETIONS)),
            ("responses", Endpoint::at(paths::RESPONSES)),
            ("messages", Endpoint::at(paths::MESSAGES)),
            (
                "generate-content",
                Endpoint {
                    path: paths::GENERATE_CONTENT,
                    stream: Some(paths::STREAM_GENERATE_CONTENT),
                },
            ),
        ]),
        Workload::Embedding => Protocols::from([("embeddings", Endpoint::at(paths::EMBEDDINGS))]),
    }
}

#[derive(Serialize)]
struct Endpoints {
    #[serde(skip_serializing_if = "Option::is_none")]
    models: Option<&'static str>,
    #[serde(flatten)]
    workloads: BTreeMap<Workload, Protocols>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mcp: Option<&'static str>,
}

pub(super) struct Directory {
    endpoints: Endpoints,
    services: Vec<String>,
    local_origin: String,
    public_origin: Option<String>,
}

impl Directory {
    pub(super) fn new(config: &Compiled, address: SocketAddr) -> anyhow::Result<Self> {
        let mut workloads = BTreeMap::new();
        for model in config.llm.models.values() {
            for &workload in &model.workloads {
                workloads
                    .entry(workload)
                    .or_insert_with(|| protocols(workload));
            }
        }
        let endpoints = Endpoints {
            models: (!config.llm.models.is_empty()).then_some(paths::MODELS),
            workloads,
            mcp: (!config.mcp.servers.is_empty()).then_some(MCP),
        };
        let public_origin = std::env::var_os("OPENLYNX_PUBLIC_ORIGIN")
            .map(|value| {
                value.to_str().and_then(parse_origin).context(
                    "OPENLYNX_PUBLIC_ORIGIN must be an HTTP(S) origin with no credentials, path, query or fragment",
                )
            })
            .transpose()?;
        Ok(Self {
            endpoints,
            services: config.mcp.servers.keys().cloned().collect(),
            local_origin: local_origin(address),
            public_origin,
        })
    }

    pub(super) fn mount(self, router: Router) -> Router {
        router.route("/", get(Self::index).with_state(Arc::new(self)))
    }

    async fn index(
        State(directory): State<Arc<Self>>,
        request: Request,
    ) -> Result<Response, StatusCode> {
        #[derive(Serialize)]
        struct Index<'a> {
            origin: String,
            endpoints: &'a Endpoints,
        }
        let origin = match &directory.public_origin {
            Some(public) => public.clone(),
            None => direct_origin(&request, &directory.local_origin)?,
        };
        let index = Index {
            origin,
            endpoints: &directory.endpoints,
        };
        Ok(([(header::CACHE_CONTROL, "no-store")], Json(index)).into_response())
    }

    pub(super) fn write_terminal(&self, out: &mut dyn Write) -> io::Result<()> {
        let origin = &self.local_origin;
        writeln!(out, "Endpoint index: {origin}/")?;
        if let Some(models) = self.endpoints.models {
            writeln!(out, "OpenAI base URL: {origin}/v1")?;
            writeln!(out, "Models: GET {origin}{models}")?;
        }
        for protocols in self.endpoints.workloads.values() {
            for (name, endpoint) in protocols {
                writeln!(out, "{name}: POST {origin}{}", endpoint.path)?;
                if let Some(stream) = endpoint.stream {
                    writeln!(out, "{name} (stream): POST {origin}{stream}")?;
                }
            }
        }
        if let Some(template) = self.endpoints.mcp {
            for id in &self.services {
                writeln!(out, "MCP {id}: {origin}{}", template.replace("{id}", id))?;
            }
        }
        Ok(())
    }
}

fn local_origin(mut address: SocketAddr) -> String {
    match address.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => address.set_ip(Ipv4Addr::LOCALHOST.into()),
        IpAddr::V6(ip) if ip.is_unspecified() => address.set_ip(Ipv6Addr::LOCALHOST.into()),
        _ => {}
    }
    format!("http://{address}")
}

fn direct_origin(request: &Request, fallback: &str) -> Result<String, StatusCode> {
    // The listener serves HTTP. Only the operator-supplied origin may advertise HTTPS.
    let mut hosts = request.headers().get_all(header::HOST).iter();
    let host = hosts
        .next()
        .map(|value| Authority::try_from(value.as_bytes()))
        .transpose()
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    if hosts.next().is_some() {
        return Err(StatusCode::BAD_REQUEST);
    }
    match request.uri().authority().or(host.as_ref()) {
        Some(authority) => {
            parse_origin(&format!("http://{authority}")).ok_or(StatusCode::BAD_REQUEST)
        }
        None => Ok(fallback.to_owned()),
    }
}

fn parse_origin(value: &str) -> Option<String> {
    let uri = value.parse::<Uri>().ok()?;
    if !matches!(uri.scheme_str(), Some("http" | "https"))
        || uri.authority()?.as_str().contains('@')
        || uri.path() != "/"
        || uri.query().is_some()
        || value.contains('#')
    {
        return None;
    }
    let url = reqwest::Url::parse(value).ok()?;
    (url.port() != Some(0)).then(|| url.origin().ascii_serialization())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcard_listeners_advertise_a_loopback_address_with_the_bound_port() {
        for (listen, origin) in [
            ("0.0.0.0:43123", "http://127.0.0.1:43123"),
            ("[::]:43123", "http://[::1]:43123"),
            ("192.0.2.1:8190", "http://192.0.2.1:8190"),
        ] {
            assert_eq!(local_origin(listen.parse().unwrap()), origin);
        }
    }

    #[test]
    fn public_origins_identify_an_http_host_and_client_port() {
        assert_eq!(
            parse_origin("https://gateway.example:8443/").as_deref(),
            Some("https://gateway.example:8443")
        );
        assert_eq!(
            parse_origin("http://[::1]:19530").as_deref(),
            Some("http://[::1]:19530")
        );
        for invalid in [
            "file:///tmp",
            "https://user@gw.test",
            "https://gw.test/v1",
            "https://gw.test?token=fixture",
            "https://gw.test/#anchor",
            "http://gw.test:0",
        ] {
            assert!(parse_origin(invalid).is_none(), "{invalid}");
        }
    }
}
