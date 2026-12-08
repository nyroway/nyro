//! Startup and graceful shutdown for the personal gateway.
mod endpoints;

use crate::{bootstrap, client_key, http, personal, shutdown_signal};
use anyhow::Context;
use clap::{ArgGroup, Args};
use openlynx_config::gateway::{Config, MAX_CONFIG_BYTES};
use openlynx_kernel::{Candidate, Host};
use std::{
    io::{self, IsTerminal, Read, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

#[derive(Args)]
#[command(group(ArgGroup::new("source").args(["config", "model", "database"])))]
#[command(
    after_help = "With --config or --model, the terminal displays the gateway endpoints. Use YAML keys or set OPENLYNX_CLIENT_KEY for unattended use. Otherwise a terminal displays a temporary client key for this run."
)]
pub(crate) struct Options {
    /// Read a personal gateway YAML file once and serve its models and MCP services.
    #[arg(short, long, value_name = "FILE")]
    config: Option<PathBuf>,
    /// Serve one built-in provider/model or custom model using an upstream key from the environment.
    #[arg(long, value_name = "ID")]
    model: Option<String>,
    /// Complete upstream endpoint for a custom model, including the protocol path.
    #[arg(long, value_name = "URL", requires = "model", conflicts_with_all = ["config", "database"])]
    api_base: Option<String>,
    /// Personal SQLite path (defaults to ~/.openlynx/openlynx.db).
    #[arg(long, env = "OPENLYNX_DATABASE", value_name = "PATH")]
    database: Option<PathBuf>,
    #[arg(long, env = "OPENLYNX_LISTEN", default_value = "127.0.0.1:19530")]
    listen: SocketAddr,
    #[arg(long, env = "OPENLYNX_CONCURRENCY", default_value_t = 64)]
    concurrency: usize,
}

fn read_config(path: &Path) -> anyhow::Result<Config> {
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
    file.take(MAX_CONFIG_BYTES as u64 + 1)
        .read_to_string(&mut value)
        .map_err(|_| anyhow::anyhow!("Could not read startup file"))?;
    anyhow::ensure!(
        value.len() <= MAX_CONFIG_BYTES,
        "Startup file exceeds size limit"
    );
    Config::from_yaml(&value)
}

pub(crate) async fn run(options: Options) -> anyhow::Result<()> {
    let config = if let Some(path) = options.config {
        Some(read_config(&path)?)
    } else if let Some(model) = options.model {
        Some(Config::from_model(model, options.api_base, |name| {
            std::env::var(name).ok()
        })?)
    } else {
        None
    };

    let application = Arc::new(bootstrap::Application::new(options.concurrency)?);
    let host = Arc::new(Host::new(Default::default()));
    let tracker = TaskTracker::new();
    let tcp = tokio::net::TcpListener::bind(options.listen)
        .await
        .context("Could not bind gateway listener")?;
    let address = tcp.local_addr()?;
    let mut router = http::router(host.clone(), tracker.clone());
    let console = if let Some(config) = config {
        let mut terminal = startup_terminal();
        let mut temporary_key = None;
        let compiled =
            config.compile(|| client_key::default_key(&mut temporary_key, terminal.is_some()))?;
        let directory = endpoints::Directory::new(&compiled, address)?;
        bootstrap::activate(
            &host,
            Candidate {
                version: "openlynx-personal".into(),
                fingerprint: None,
                value: application.runtime(compiled)?,
                components: vec![],
            },
        )
        .await?;
        if let Some(out) = terminal.as_mut() {
            directory.write_terminal(out)?;
            if let Some(key) = temporary_key {
                writeln!(out, "Temporary client key: {key}")
                    .context("Could not display the temporary client key")?;
            }
            out.flush()?;
        }
        router = directory.mount(router);
        None
    } else {
        let path = match options.database {
            Some(path) => path,
            None => personal::prepare_default_database()?,
        };
        let console =
            personal::Console::open(&path, application, host.clone(), address.port()).await?;
        router = personal::mount(router, console.clone());
        tracing::info!(target: "openlynx::serve", database = %path.display(), "Personal SQLite gateway initialized");
        Some(console)
    };

    let stop = CancellationToken::new();
    let shutdown = stop.clone().cancelled_owned();
    let mut listener = tokio::spawn(async move {
        axum::serve(
            tcp,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(shutdown)
        .await
    });
    tracing::info!(target: "openlynx::serve", listen = %address, "Proxy listener started; /readyz reports active configuration");
    let (signal, finished) = tokio::select! {
        signal = shutdown_signal() => (signal, None),
        result = &mut listener => (Ok(()), Some(result)),
    };

    stop.cancel();
    let stopped = host.shutdown().await;
    let drained = match finished {
        Some(result) => Ok(result),
        None => tokio::time::timeout(Duration::from_secs(5), &mut listener).await,
    };
    if drained.is_err() {
        listener.abort();
        let _ = listener.await;
    }
    tracker.close();
    let tracked = tokio::time::timeout(Duration::from_secs(5), tracker.wait()).await;
    // Response finalizers enqueue the last SQLite records as their bodies drain.
    if let Some(console) = console {
        console.close().await?;
    }
    signal.context("Shutdown signal failed")?;
    stopped?;
    drained
        .context("HTTP connections did not drain")?
        .context("Gateway listener task failed")?
        .context("Gateway listener failed")?;
    tracked.context("Response cleanup did not finish")?;
    Ok(())
}

fn startup_terminal() -> Option<Box<dyn Write + Send>> {
    if io::stderr().is_terminal() {
        Some(Box::new(io::stderr()))
    } else if io::stdout().is_terminal() {
        Some(Box::new(io::stdout()))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use clap::error::ErrorKind;

    #[test]
    fn personal_sources_work_with_or_without_serve_and_are_exclusive() {
        for prefix in [&["openlynx", "serve"][..], &["openlynx"]] {
            let parse = |args: &[&str]| crate::Cli::from_args(prefix.iter().chain(args).copied());
            let endpoint = "http://localhost/v1/messages";
            for args in [
                &[][..],
                &["--database", "personal.db"],
                &["--config", "gateway.yaml"],
                &["--model", "deepseek/future-model"],
                &["--model", "my-model", "--api-base", endpoint],
            ] {
                let crate::Command::Serve(options) = parse(args).unwrap().command else {
                    panic!("expected the serve command")
                };
                assert_eq!(options.listen.to_string(), "127.0.0.1:19530");
            }
            for args in [
                ["--model", "m", "--config", "file"],
                ["--model", "m", "--database", "db"],
                ["--config", "file", "--database", "db"],
                ["--config", "file", "--api-base", endpoint],
                ["--database", "db", "--api-base", endpoint],
            ] {
                assert_eq!(
                    parse(&args).err().unwrap().kind(),
                    ErrorKind::ArgumentConflict
                );
            }
            assert_eq!(
                parse(&["--api-base", endpoint]).err().unwrap().kind(),
                ErrorKind::MissingRequiredArgument
            );
        }
    }

    #[test]
    fn retired_subcommands_and_options_are_rejected() {
        let proxy = crate::Cli::from_args(["openlynx", "proxy", "--help"])
            .err()
            .unwrap();
        assert_eq!(proxy.kind(), ErrorKind::InvalidSubcommand);
        for option in [
            "--admin-token-file",
            "--admin-listen",
            "--postgres-url-file",
            "--enable-proxy",
            "--sync-listen",
            "--sync-token-file",
            "--server",
            "--node-id",
        ] {
            let error = crate::Cli::from_args(["openlynx", "serve", option])
                .err()
                .unwrap();
            assert_eq!(error.kind(), ErrorKind::UnknownArgument, "{option}");
        }
    }

    #[test]
    fn root_help_and_version_stay_on_the_root_command() {
        for flag in ["--help", "-h"] {
            let error = crate::Cli::from_args(["openlynx", flag]).err().unwrap();
            assert_eq!(error.kind(), ErrorKind::DisplayHelp);
            assert!(error.to_string().contains("openlynx [serve] [OPTIONS]"));
            assert!(!error.to_string().contains("proxy"));
        }
        for flag in ["--version", "-V"] {
            let error = crate::Cli::from_args(["openlynx", flag]).err().unwrap();
            assert_eq!(error.kind(), ErrorKind::DisplayVersion);
        }
    }
}
