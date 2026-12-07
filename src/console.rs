//! Offline maintenance for the personal SQLite console.
use clap::{Args, Subcommand};
use openlynx_control::personal::{Store, password::ConsolePassword};
use std::{io, path::PathBuf};

#[derive(Args)]
pub(crate) struct Options {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Set or clear the password on an offline personal database.
    Passwd(PasswdOptions),
}

#[derive(Args)]
struct PasswdOptions {
    /// Personal SQLite path (defaults to ~/.openlynx/openlynx.db).
    #[arg(long, env = "OPENLYNX_DATABASE", value_name = "PATH")]
    database: Option<PathBuf>,
    /// Remove the console password and restore passwordless local access.
    #[arg(long)]
    clear: bool,
}

pub(crate) async fn run(options: Options) -> anyhow::Result<()> {
    match options.command {
        None => {
            help().print_help()?;
            println!();
            Ok(())
        }
        Some(Command::Passwd(options)) => {
            run_passwd_with(
                options,
                crate::client_key::default_database_path,
                |prompt| rpassword::prompt_password(prompt),
            )
            .await
        }
    }
}

pub(crate) fn help() -> clap::Command {
    <Command as clap::Subcommand>::augment_subcommands(
        clap::Command::new("openlynx console")
            .about("Run offline maintenance for the personal console"),
    )
}

fn requested_password(
    clear: bool,
    mut prompt: impl FnMut(&str) -> io::Result<String>,
) -> anyhow::Result<Option<ConsolePassword>> {
    if clear {
        return Ok(None);
    }
    let password = prompt("New console password: ")?;
    let confirmation = prompt("Confirm new console password: ")?;
    anyhow::ensure!(password == confirmation, "Console passwords do not match");
    Ok(Some(ConsolePassword::hash(&password)?))
}

async fn run_passwd_with(
    options: PasswdOptions,
    default_database: impl FnOnce() -> anyhow::Result<PathBuf>,
    prompt: impl FnMut(&str) -> io::Result<String>,
) -> anyhow::Result<()> {
    let path = match options.database {
        Some(path) => path,
        None => default_database()?,
    };
    // Opening first avoids collecting a password for a missing, foreign, or live database.
    let mut store = Store::open_existing(&path).await?;
    let password = match requested_password(options.clear, prompt) {
        Ok(password) => password,
        Err(error) => {
            store.close().await?;
            return Err(error);
        }
    };
    let changed = store.set_console_password(password.as_ref()).await;
    let closed = store.close().await;
    changed?;
    closed?;
    if password.is_some() {
        println!("Console password updated.");
    } else {
        println!("Console password cleared.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use openlynx_control::personal::Store;
    use std::{collections::VecDeque, io};

    async fn create_database(path: &std::path::Path) {
        Store::open(path, || "test-client-key".into())
            .await
            .unwrap()
            .close()
            .await
            .unwrap();
    }

    fn answers(values: &[&str]) -> impl FnMut(&str) -> io::Result<String> {
        let mut values = values
            .iter()
            .map(|value| (*value).to_owned())
            .collect::<VecDeque<_>>();
        move |_| Ok(values.pop_front().expect("unexpected password prompt"))
    }

    async fn saved_password(path: &std::path::Path, password: &str) -> bool {
        let mut store = Store::open_existing(path).await.unwrap();
        let verifies = store
            .console_password()
            .await
            .unwrap()
            .is_some_and(|hash| hash.verifies(password));
        store.close().await.unwrap();
        verifies
    }

    #[tokio::test]
    async fn password_change_uses_custom_and_default_database_paths() {
        for custom in [true, false] {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("personal.db");
            create_database(&path).await;
            let options = PasswdOptions {
                database: custom.then(|| path.clone()),
                clear: false,
            };
            run_passwd_with(
                options,
                || Ok(path.clone()),
                answers(&["new-password", "new-password"]),
            )
            .await
            .unwrap();
            assert!(saved_password(&path, "new-password").await);
            assert!(!saved_password(&path, "wrong-password").await);
        }
    }

    #[tokio::test]
    async fn mismatch_does_not_change_the_existing_password() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("personal.db");
        create_database(&path).await;
        let options = PasswdOptions {
            database: Some(path.clone()),
            clear: false,
        };
        let error = run_passwd_with(options, || unreachable!(), answers(&["first", "second"]))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("do not match"));
        let mut store = Store::open_existing(&path).await.unwrap();
        assert!(store.console_password().await.unwrap().is_none());
        store.close().await.unwrap();
    }

    #[tokio::test]
    async fn clear_is_explicit_and_never_prompts() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("personal.db");
        create_database(&path).await;
        let options = PasswdOptions {
            database: Some(path.clone()),
            clear: false,
        };
        run_passwd_with(
            options,
            || unreachable!(),
            answers(&["existing", "existing"]),
        )
        .await
        .unwrap();

        run_passwd_with(
            PasswdOptions {
                database: Some(path.clone()),
                clear: true,
            },
            || unreachable!(),
            |_| panic!("--clear must not prompt"),
        )
        .await
        .unwrap();
        let mut store = Store::open_existing(&path).await.unwrap();
        assert!(store.console_password().await.unwrap().is_none());
        store.close().await.unwrap();
    }

    #[tokio::test]
    async fn missing_and_busy_databases_fail_without_creating_or_prompting() {
        let directory = tempfile::tempdir().unwrap();
        let missing = directory.path().join("missing.db");
        let error = run_passwd_with(
            PasswdOptions {
                database: Some(missing.clone()),
                clear: false,
            },
            || unreachable!(),
            |_| panic!("a missing database must fail before prompting"),
        )
        .await
        .unwrap_err();
        assert!(!missing.exists());
        assert!(!error.to_string().is_empty());

        let path = directory.path().join("busy.db");
        let owner = Store::open(&path, || "test-client-key".into())
            .await
            .unwrap();
        let error = run_passwd_with(
            PasswdOptions {
                database: Some(path),
                clear: true,
            },
            || unreachable!(),
            |_| panic!("a busy database must fail before prompting"),
        )
        .await
        .unwrap_err();
        assert!(error.to_string().to_ascii_lowercase().contains("stop"));
        owner.close().await.unwrap();
    }
}
