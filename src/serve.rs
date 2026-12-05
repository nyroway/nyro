//! Process composition for personal gateways and resource-based deployments.
use crate::{
    bootstrap::Application,
    control::{self, Control},
    gateway::GatewayRuntime,
    http, personal, shutdown_signal,
};
use anyhow::Context;
use clap::{ArgGroup, Args};
use nyro_config::compile::Snapshot;
use nyro_config::gateway::{Config as GatewayConfig, MAX_CONFIG_BYTES};
use nyro_kernel::Host;
use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

#[derive(Args, Clone)]
pub(crate) struct DataOptions {
    #[arg(long, env = "NYRO_LISTEN", default_value = "127.0.0.1:19530")]
    pub(crate) listen: SocketAddr,
    #[arg(long, env = "NYRO_CONCURRENCY", default_value_t = 64)]
    pub(crate) concurrency: usize,
}
#[derive(Args)]
pub(crate) struct ProxyOptions {
    /// Read runtime resources once at startup.
    #[arg(
        short,
        long,
        env = "NYRO_CONFIG",
        required_unless_present = "server",
        conflicts_with = "server"
    )]
    config: Option<PathBuf>,
    /// HTTPS control-plane origin (HTTP is permitted only for loopback testing).
    #[arg(long, env = "NYRO_SERVER", requires_all = ["sync_token_file", "node_id"])]
    server: Option<String>,
    #[arg(long, env = "NYRO_SYNC_TOKEN_FILE", requires = "server")]
    sync_token_file: Option<PathBuf>,
    #[arg(long, env = "NYRO_NODE_ID", requires = "server")]
    node_id: Option<String>,
    #[command(flatten)]
    data: DataOptions,
}
#[derive(Args)]
#[command(group(ArgGroup::new("source")
    .args(["config", "model", "database", "postgres_url_file"])))]
#[command(group(ArgGroup::new("admin_database").args(["database", "postgres_url_file"])))]
#[command(group(ArgGroup::new("personal")
    .args(["config", "model"])
    .conflicts_with_all(["admin_token_file", "admin_listen", "enable_proxy", "sync_listen", "sync_token_file"])))]
pub(crate) struct Options {
    /// Read a personal gateway YAML file once and serve its models and MCP services.
    #[arg(short, long, value_name = "FILE")]
    config: Option<PathBuf>,
    /// Serve one built-in provider/model or custom model using an upstream key from the environment.
    #[arg(long, value_name = "ID")]
    model: Option<String>,
    /// Complete upstream endpoint for a custom model, including the protocol path.
    #[arg(
        long, value_name = "URL", requires = "model",
        conflicts_with_all = ["config", "database", "postgres_url_file"]
    )]
    api_base: Option<String>,
    /// Personal SQLite path (defaults to ~/.openlynx/openlynx.db).
    #[arg(long, env = "NYRO_DATABASE", value_name = "PATH")]
    database: Option<PathBuf>,
    #[arg(long, env = "NYRO_POSTGRES_URL_FILE", requires = "admin_token_file")]
    postgres_url_file: Option<PathBuf>,
    #[arg(
        long,
        env = "NYRO_ADMIN_LISTEN",
        default_value = "127.0.0.1:19531",
        requires = "admin_token_file"
    )]
    admin_listen: SocketAddr,
    /// Select the resource-based control plane and read its admin credential.
    #[arg(long, env = "NYRO_ADMIN_TOKEN_FILE", requires = "admin_database")]
    admin_token_file: Option<PathBuf>,
    /// Run an embedded gateway using the same snapshot/application contract as remote nodes.
    #[arg(
        long,
        env = "NYRO_ENABLE_PROXY",
        default_value_t = false,
        requires = "admin_token_file"
    )]
    enable_proxy: bool,
    /// Dedicated loopback listener. Expose remotely through an HTTPS reverse proxy.
    #[arg(long, env = "NYRO_SYNC_LISTEN", requires_all = ["sync_token_file", "admin_token_file"])]
    sync_listen: Option<SocketAddr>,
    #[arg(long, env = "NYRO_SYNC_TOKEN_FILE", requires = "sync_listen")]
    sync_token_file: Option<PathBuf>,
    #[command(flatten)]
    data: DataOptions,
}
pub(crate) fn read_file(path: &Path, max: usize) -> anyhow::Result<String> {
    use std::io::Read;
    anyhow::ensure!(
        std::fs::metadata(path)
            .map_err(|_| anyhow::anyhow!("Could not read startup file"))?
            .is_file(),
        "Startup input must be a regular file"
    );
    let file =
        std::fs::File::open(path).map_err(|_| anyhow::anyhow!("Could not read startup file"))?;
    anyhow::ensure!(
        file.metadata()?.is_file(),
        "Startup input must be a regular file"
    );
    let mut value = String::new();
    file.take(max as u64 + 1)
        .read_to_string(&mut value)
        .map_err(|_| anyhow::anyhow!("Could not read startup file"))?;
    anyhow::ensure!(value.len() <= max, "Startup file exceeds size limit");
    Ok(value)
}
fn token(path: &Path) -> anyhow::Result<String> {
    let token = read_file(path, 1024)?
        .trim_end_matches(['\r', '\n'])
        .to_owned();
    anyhow::ensure!(
        token.len() >= 16 && token.bytes().all(|b| b.is_ascii_graphic()),
        "Token must contain 16 to 1024 visible ASCII characters"
    );
    Ok(token)
}
fn keys(token: String) -> anyhow::Result<nyro_authn::KeyAuth> {
    Ok(nyro_authn::KeyAuth::new(vec![nyro_authn::KeyCredential {
        id: "admin".into(),
        secret: token,
        enabled: true,
        expires_at: None,
    }])?)
}
fn follow<S: nyro_sync::Source<Snapshot> + 'static>(
    source: S,
    node: String,
    application: Arc<Application>,
    host: Arc<Host<GatewayRuntime>>,
    stop: CancellationToken,
) -> tokio::task::JoinHandle<Result<(), nyro_sync::Error>> {
    tokio::spawn(async move {
        nyro_sync::run(&source, &node, stop, |snapshot| {
            let application = application.clone();
            let host = host.clone();
            async move { application.apply(&host, &snapshot.config).await }
        })
        .await
    })
}
fn listener(
    tasks: &mut tokio::task::JoinSet<anyhow::Result<()>>,
    tcp: tokio::net::TcpListener,
    app: axum::Router,
    stop: CancellationToken,
) {
    tasks.spawn(async move {
        axum::serve(tcp, app.into_make_service_with_connect_info::<SocketAddr>())
            .with_graceful_shutdown(stop.cancelled_owned())
            .await
            .context("Listener failed")
    });
}
enum Management {
    Resources(Arc<Control>),
    Personal(Arc<personal::Console>),
}

async fn finish(
    mut tasks: tokio::task::JoinSet<anyhow::Result<()>>,
    mut sync: Option<tokio::task::JoinHandle<Result<(), nyro_sync::Error>>>,
    stop: CancellationToken,
    host: Option<Arc<Host<GatewayRuntime>>>,
    control: Option<Management>,
    tracker: TaskTracker,
) -> anyhow::Result<()> {
    let outcome = tokio::select! {
        result = shutdown_signal() => result.context("Shutdown signal failed"),
        result = tasks.join_next() => match result { Some(Ok(result)) => result, _ => Err(anyhow::anyhow!("Listener task failed")) },
        result = async { match sync.as_mut() { Some(task) => task.await.map_err(anyhow::Error::from)?.map_err(anyhow::Error::from), None => std::future::pending().await } } => result,
    };
    stop.cancel();
    let personal = match control {
        Some(Management::Personal(console)) => Some(console),
        Some(Management::Resources(control)) => {
            control.shutdown().await;
            None
        }
        None => None,
    };
    // Cancellation wakes long polls; an application transition is owned by the kernel.
    if let Some(task) = sync.as_mut()
        && !task.is_finished()
    {
        let _ = task.await;
    }
    let cleanup = if let Some(host) = &host {
        host.shutdown().await.map_err(anyhow::Error::from)
    } else {
        Ok(())
    };
    let drained = tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(task) = tasks.join_next().await {
            task??;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await;
    tasks.shutdown().await;
    tracker.close();
    let tracked = tokio::time::timeout(Duration::from_secs(5), tracker.wait()).await;
    // Response finalizers enqueue the last SQLite records as their bodies drain.
    let closed = match personal {
        Some(console) => console.close().await,
        None => Ok(()),
    };
    outcome?;
    closed?;
    cleanup?;
    drained.context("HTTP connections did not drain")??;
    tracked.context("Response cleanup did not finish")?;
    Ok(())
}
pub(crate) async fn proxy(options: ProxyOptions) -> anyhow::Result<()> {
    let source = match (options.config, options.server) {
        (Some(path), None) => Source::Resources(path),
        (None, Some(server)) => Source::Remote {
            server,
            node: options.node_id.context("Node ID required")?,
            token_file: options.sync_token_file.context("Sync token required")?,
        },
        _ => anyhow::bail!("Exactly one configuration source is required"),
    };
    run_gateway(options.data, source).await
}

enum Source {
    Personal(GatewayConfig),
    Database(PathBuf),
    Resources(PathBuf),
    Remote {
        server: String,
        node: String,
        token_file: PathBuf,
    },
}

async fn run_gateway(data: DataOptions, source: Source) -> anyhow::Result<()> {
    let application = Arc::new(Application::new(data.concurrency)?);
    let host = Arc::new(Host::new(Default::default()));
    let stop = CancellationToken::new();
    let tracker = TaskTracker::new();
    let tcp = tokio::net::TcpListener::bind(data.listen)
        .await
        .context("Could not bind proxy listener")?;
    let mut router = http::router(host.clone(), tracker.clone());
    let mut management = None;
    let sync = match source {
        Source::Personal(config) => {
            let compiled = config.compile(crate::client_key::load_default)?;
            crate::bootstrap::activate(
                &host,
                nyro_kernel::Candidate {
                    version: "openlynx-personal".into(),
                    fingerprint: None,
                    value: application.runtime(compiled)?,
                    components: vec![],
                },
            )
            .await?;
            None
        }
        Source::Database(path) => {
            let console =
                personal::Console::open(&path, application, host.clone(), tcp.local_addr()?.port())
                    .await?;
            router = personal::mount(router, console.clone());
            management = Some(Management::Personal(console));
            tracing::info!(target: "nyro::serve", database = %path.display(), "Personal SQLite gateway initialized");
            None
        }
        Source::Resources(path) => {
            let resources = nyro_config::resources::Resources::from_yaml(&read_file(
                &path,
                nyro_control::MAX_CONFIG_BYTES,
            )?)?;
            application
                .apply(&host, &Snapshot::file(resources))
                .await
                .map_err(|_| anyhow::anyhow!("Could not activate resource configuration"))?;
            None
        }
        Source::Remote {
            server,
            node,
            token_file,
        } => {
            anyhow::ensure!(
                (1..=128).contains(&node.len())
                    && node
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)),
                "Invalid node ID"
            );
            let client = nyro_sync::HttpClient::<Snapshot>::new(&server, &token(&token_file)?)?;
            Some(follow(
                client,
                node,
                application,
                host.clone(),
                stop.clone(),
            ))
        }
    };
    let mut tasks = tokio::task::JoinSet::new();
    listener(&mut tasks, tcp, router, stop.clone());
    tracing::info!(target: "nyro::serve", listen = %data.listen, "Proxy listener started; /readyz reports active configuration");
    finish(tasks, sync, stop, Some(host), management, tracker).await
}
pub(crate) async fn run(options: Options) -> anyhow::Result<()> {
    let personal = if let Some(path) = options.config {
        Some(GatewayConfig::from_yaml(&read_file(
            &path,
            MAX_CONFIG_BYTES,
        )?)?)
    } else if let Some(model) = options.model {
        Some(GatewayConfig::from_model(
            model,
            options.api_base,
            |name| std::env::var(name).ok(),
        )?)
    } else {
        None
    };
    if let Some(config) = personal {
        return run_gateway(options.data, Source::Personal(config)).await;
    }
    if options.admin_token_file.is_none() {
        let path = match options.database {
            Some(path) => path,
            None => crate::client_key::default_database()?,
        };
        return run_gateway(options.data, Source::Database(path)).await;
    }
    anyhow::ensure!(
        options.admin_listen.ip().is_loopback(),
        "Admin listener must use loopback"
    );
    if let Some(listen) = options.sync_listen {
        anyhow::ensure!(
            listen.ip().is_loopback(),
            "Sync listener must use loopback behind an HTTPS reverse proxy"
        );
    }
    let admin_token = token(
        options
            .admin_token_file
            .as_deref()
            .context("Admin token required")?,
    )?;
    let sync_token = options.sync_token_file.as_deref().map(token).transpose()?;
    anyhow::ensure!(
        sync_token.as_ref() != Some(&admin_token),
        "Admin and sync tokens must be different"
    );
    let mut store = match (&options.database, &options.postgres_url_file) {
        (Some(path), None) => nyro_control::resource::Store::open(path).await?,
        (None, Some(path)) => {
            nyro_control::resource::Store::open_postgres(
                read_file(path, 16384)?.trim_end_matches(['\r', '\n']),
            )
            .await?
        }
        _ => anyhow::bail!("Exactly one database source is required"),
    };
    let snapshot = store.snapshot().await?;
    let control = Control::new(store, snapshot, keys(admin_token)?)?;
    let admin = tokio::net::TcpListener::bind(options.admin_listen)
        .await
        .context("Could not bind admin listener")?;
    let sync_tcp = match options.sync_listen {
        Some(listen) => Some(
            tokio::net::TcpListener::bind(listen)
                .await
                .context("Could not bind sync listener")?,
        ),
        None => None,
    };
    let data_tcp = if options.enable_proxy {
        Some(
            tokio::net::TcpListener::bind(options.data.listen)
                .await
                .context("Could not bind data listener")?,
        )
    } else {
        None
    };
    let stop = CancellationToken::new();
    let tracker = TaskTracker::new();
    let mut tasks = tokio::task::JoinSet::new();
    listener(
        &mut tasks,
        admin,
        control::router(control.clone()),
        stop.clone(),
    );
    if let Some(tcp) = sync_tcp {
        listener(
            &mut tasks,
            tcp,
            nyro_sync::http_router(control.hub.clone(), sync_token.as_deref().unwrap())?,
            stop.clone(),
        );
    }
    let (host, sync) = if let Some(tcp) = data_tcp {
        let application = Arc::new(Application::new(options.data.concurrency)?);
        let host = Arc::new(Host::new(Default::default()));
        let sync = follow(
            control.hub.clone(),
            "embedded".into(),
            application,
            host.clone(),
            stop.clone(),
        );
        listener(
            &mut tasks,
            tcp,
            http::router(host.clone(), tracker.clone()),
            stop.clone(),
        );
        (Some(host), Some(sync))
    } else {
        (None, None)
    };
    tracing::info!(target: "nyro::serve", admin_listen = %options.admin_listen, proxy = options.enable_proxy, "Control plane ready");
    finish(
        tasks,
        sync,
        stop,
        host,
        Some(Management::Resources(control)),
        tracker,
    )
    .await
}
#[cfg(test)]
mod tests {
    #[test]
    fn personal_sources_work_with_or_without_serve_and_are_exclusive() {
        use clap::error::ErrorKind::{ArgumentConflict, MissingRequiredArgument};

        for prefix in [&["openlynx", "serve"][..], &["openlynx"]] {
            let parse = |args: &[&str]| crate::Cli::from_args(prefix.iter().chain(args).copied());
            for source in [
                ["--model", "deepseek/future-model"],
                ["--config", "gateway.yaml"],
            ] {
                let crate::Command::Serve(options) = parse(&source).unwrap().command else {
                    panic!()
                };
                assert_eq!(options.data.listen.to_string(), "127.0.0.1:19530");
                let conflicts: &[&[&str]] = &[
                    &["--database", "db", "--admin-token-file", "token"],
                    &["--postgres-url-file", "url", "--admin-token-file", "token"],
                    &["--admin-listen", "127.0.0.1:19531"],
                    &["--admin-token-file", "token"],
                    &["--enable-proxy"],
                    &[
                        "--sync-listen",
                        "127.0.0.1:19532",
                        "--sync-token-file",
                        "token",
                    ],
                ];
                for &extra in conflicts {
                    let args = [&source[..], extra].concat();
                    assert_eq!(
                        parse(&args).err().unwrap().kind(),
                        ArgumentConflict,
                        "{args:?}"
                    );
                }
            }
            let endpoint = "http://localhost/v1/messages";
            assert!(parse(&["--model", "my-model", "--api-base", endpoint]).is_ok());
            assert!(parse(&["--database", "db", "--admin-token-file", "token"]).is_ok());
            let conflicts: &[&[&str]] = &[
                &["--model", "m", "--config", "file"],
                &["--config", "file", "--api-base", endpoint],
                &[
                    "--database",
                    "db",
                    "--admin-token-file",
                    "token",
                    "--api-base",
                    endpoint,
                ],
                &[
                    "--postgres-url-file",
                    "url",
                    "--admin-token-file",
                    "token",
                    "--api-base",
                    endpoint,
                ],
            ];
            for &args in conflicts {
                assert_eq!(
                    parse(args).err().unwrap().kind(),
                    ArgumentConflict,
                    "{args:?}"
                );
            }
            assert_eq!(
                parse(&["--api-base", endpoint]).err().unwrap().kind(),
                MissingRequiredArgument
            );
            assert!(parse(&[]).is_ok());
            assert!(parse(&["--database", "personal.db"]).is_ok());
            assert!(parse(&["--admin-token-file", "token"]).is_err());
            assert!(parse(&["--enable-proxy"]).is_err());
        }
    }

    #[test]
    fn root_help_and_version_stay_on_the_root_command() {
        for flag in ["--help", "-h"] {
            let error = crate::Cli::from_args(["openlynx", flag]).err().unwrap();
            assert_eq!(error.kind(), clap::error::ErrorKind::DisplayHelp);
            assert!(error.to_string().contains("openlynx [serve] [OPTIONS]"));
            assert!(error.to_string().contains("proxy"));
        }
        for flag in ["--version", "-V"] {
            let error = crate::Cli::from_args(["openlynx", flag]).err().unwrap();
            assert_eq!(error.kind(), clap::error::ErrorKind::DisplayVersion);
        }
    }

    #[test]
    fn resource_control_mode_keeps_proxy_opt_in_and_proxy_requires_one_source() {
        let cli = crate::Cli::from_args([
            "openlynx",
            "serve",
            "--database",
            "control.db",
            "--admin-token-file",
            "token",
        ])
        .unwrap();
        let crate::Command::Serve(options) = cli.command else {
            panic!()
        };
        assert!(!options.enable_proxy);
        assert!(crate::Cli::from_args(["openlynx", "proxy"]).is_err());
        assert!(crate::Cli::from_args(["openlynx", "proxy", "--config", "resources.yaml"]).is_ok());
        assert!(
            crate::Cli::from_args(["openlynx", "proxy", "--server", "https://example.test"])
                .is_err()
        );
        assert!(
            crate::Cli::from_args([
                "openlynx",
                "proxy",
                "--config",
                "resources.yaml",
                "--server",
                "https://example.test"
            ])
            .is_err()
        );
    }
}
