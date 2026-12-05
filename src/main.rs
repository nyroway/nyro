mod bootstrap;
mod client_key;
mod console;
mod control;
mod gateway;
mod http;
mod personal;
mod serve;

use clap::{CommandFactory, Parser, Subcommand};
use std::ffi::OsString;

#[derive(Parser)]
#[command(
    name = env!("CARGO_BIN_NAME"), version, about,
    override_usage = "openlynx [serve] [OPTIONS]\n       openlynx proxy [OPTIONS]\n       openlynx console [COMMAND]",
    after_help = "Run 'openlynx' to start the personal SQLite gateway. See 'openlynx serve --help' for database, YAML and single-model options."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

impl Cli {
    fn from_args(args: impl IntoIterator<Item = impl Into<OsString>>) -> Result<Self, clap::Error> {
        let mut arguments = args.into_iter().map(Into::into);
        let binary = arguments
            .next()
            .unwrap_or_else(|| env!("CARGO_BIN_NAME").into());
        let arguments = arguments.collect::<Vec<_>>();
        // Let clap validate both spellings with the same serve options.
        let implicit = arguments.first().is_none_or(|arg| {
            arg.as_encoded_bytes().starts_with(b"-")
                && !matches!(arg.to_str(), Some("-h" | "--help" | "-V" | "--version"))
        });
        let console_password = matches!(
            arguments.as_slice(),
            [console, passwd, ..]
                if console == "console" && passwd == "passwd"
        );
        Self::try_parse_from(
            std::iter::once(binary)
                .chain(implicit.then(|| "serve".into()))
                .chain(arguments),
        )
        .map_err(|error| {
            if console_password && error.use_stderr() {
                clap::Error::raw(
                    error.kind(),
                    "invalid console password arguments. Enter the password at the terminal prompt. Run 'openlynx console passwd --help' for usage.",
                )
                .with_cmd(&Self::command())
            } else {
                error
            }
        })
    }
}

#[derive(Subcommand)]
enum Command {
    /// Start the personal SQLite gateway, serve a YAML file or serve one model.
    Serve(serve::Options),
    /// Run the data plane from a startup file or a remote control plane.
    Proxy(serve::ProxyOptions),
    /// Run offline maintenance for the personal console.
    Console(console::Options),
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::from_args(std::env::args_os()).unwrap_or_else(|error| error.exit());
    use tracing_subscriber::prelude::*;
    tracing_subscriber::registry()
        // The SDK emits wire payloads. An independent target filter cannot be
        // overridden by more specific RUST_LOG directives (e.g. rmcp::service).
        .with(tracing_subscriber::filter::filter_fn(|metadata| {
            metadata.target() != "rmcp" && !metadata.target().starts_with("rmcp::")
        }))
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "nyro=info".into()),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();
    match cli.command {
        Command::Serve(options) => serve::run(options).await,
        Command::Proxy(options) => serve::proxy(options).await,
        Command::Console(options) => console::run(options).await,
    }
}

async fn shutdown_signal() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        tokio::select! {
            result = tokio::signal::ctrl_c() => result,
            _ = terminate.recv() => Ok(()),
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await
}

#[cfg(test)]
mod console_cli_tests {
    use super::*;

    #[test]
    fn console_and_offline_password_commands_parse_without_a_positional_secret() {
        let cli = Cli::from_args(["openlynx", "console"]).unwrap();
        assert!(matches!(cli.command, Command::Console(_)));
        assert!(
            console::help()
                .render_long_help()
                .to_string()
                .contains("passwd")
        );

        let cli =
            Cli::from_args(["openlynx", "console", "passwd", "--database", "personal.db"]).unwrap();
        assert!(matches!(cli.command, Command::Console(_)));
        assert!(Cli::from_args(["openlynx", "console", "passwd", "--clear"]).is_ok());

        let marker = "accidental-plaintext-marker";
        for argument in [
            marker.to_owned(),
            format!("--clear={marker}"),
            format!("--help={marker}"),
        ] {
            let error = Cli::from_args(["openlynx", "console", "passwd", &argument])
                .err()
                .unwrap();
            assert!(error.use_stderr());
            let rendered = error.to_string();
            assert!(!rendered.contains(marker));
            assert!(rendered.contains("terminal prompt"));
            assert!(rendered.contains("--help"));
        }
        let help = Cli::from_args(["openlynx", "console", "passwd", "--help"])
            .err()
            .unwrap();
        assert_eq!(help.kind(), clap::error::ErrorKind::DisplayHelp);
        assert!(help.to_string().contains("--clear"));
    }

    #[test]
    fn root_help_lists_console_maintenance() {
        let help = Cli::from_args(["openlynx", "--help"])
            .err()
            .unwrap()
            .to_string();
        assert!(help.contains("console"));
        assert!(help.contains("maintenance"));
    }
}
