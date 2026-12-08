#![cfg(unix)]

use anyhow::Result;
use reqwest::Client;
use rustix::{
    fs::{Mode, OFlags, open},
    process::{Pid, Signal, ioctl_tiocsctty, kill_process, setsid},
    pty::{grantpt, ptsname, unlockpt},
    termios::{LocalModes, tcgetattr},
};
use serde_json::{Value, json};
use std::{
    env,
    ffi::OsStr,
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    os::unix::{ffi::OsStrExt, fs::PermissionsExt, process::CommandExt},
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};
use tempfile::{NamedTempFile, tempdir};

const UPSTREAM_KEY: &str = "upstream-test-secret";
const ENV_KEY: &str = "environment-client-test-key";
const YAML_KEY: &str = "client-test-secret";
const CHAT_URL: &str = "http://127.0.0.1:1/v1/chat/completions";
const CHAT_YAML: &str = "
models:
  - {id: my-model, api_base: http://127.0.0.1:1/v1/chat/completions, api_key: env.OPENLYNX_API_KEY}
keys: []
";

fn command(home: &Path) -> Command {
    let binary =
        env::var_os("OPENLYNX_BINARY").unwrap_or_else(|| env!("CARGO_BIN_EXE_openlynx").into());
    let mut command = Command::new(binary);
    command.env_clear().envs(
        env::vars_os()
            .filter(|(key, _)| !key.as_bytes().starts_with(b"OPENLYNX_") && key != "RUST_LOG"),
    );
    command
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("RUST_LOG", "off")
        .stdin(Stdio::null());
    command
}

fn model(home: &Path) -> Command {
    let mut command = command(home);
    command
        .args(["--model", "my-model", "--api-base", CHAT_URL])
        .env("OPENLYNX_API_KEY", UPSTREAM_KEY);
    command
}

fn yaml(home: &Path, contents: &str) -> Command {
    let path = home.join("gateway.yaml");
    fs::write(&path, contents).unwrap();
    let mut command = command(home);
    command
        .arg("--config")
        .arg(path)
        .env("OPENLYNX_API_KEY", UPSTREAM_KEY)
        .env("OPENLYNX_SMOKE_CLIENT_KEY", YAML_KEY);
    command
}

fn wait_for<T>(description: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(value) = check() {
            return value;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {description}"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

struct Process(Child);

impl Process {
    fn spawn(command: &mut Command) -> Self {
        Self(command.spawn().expect("start OpenLynx"))
    }

    fn assert_running(&mut self) {
        if let Some(status) = self.0.try_wait().unwrap() {
            panic!("OpenLynx exited early with {status}");
        }
    }

    fn wait(&mut self) -> ExitStatus {
        wait_for("OpenLynx to exit", || self.0.try_wait().unwrap())
    }

    fn stop(&mut self) {
        self.assert_running();
        kill_process(Pid::from_child(&self.0), Signal::TERM).unwrap();
        assert!(self.wait().success(), "gateway failed to shut down cleanly");
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let deadline = Instant::now() + Duration::from_secs(3);
            while matches!(self.0.try_wait(), Ok(None)) {
                if Instant::now() >= deadline {
                    eprintln!("timed out reaping killed OpenLynx process {}", self.0.id());
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

struct Terminal {
    master: File,
    slave: File,
    transcript: Vec<u8>,
}

impl Terminal {
    fn open() -> Self {
        let flags = OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC;
        let master = open("/dev/ptmx", flags | OFlags::NONBLOCK, Mode::empty()).unwrap();
        grantpt(&master).unwrap();
        unlockpt(&master).unwrap();
        let name = ptsname(&master, Vec::new()).unwrap();
        let slave = open(name.as_c_str(), flags, Mode::empty()).unwrap();
        Self {
            master: master.into(),
            slave: slave.into(),
            transcript: Vec::new(),
        }
    }

    fn output(&mut self) -> &str {
        // Keep our slave open. Once all pending output is read, the nonblocking master returns EAGAIN.
        if let Err(error) = (&self.master).take(65536).read_to_end(&mut self.transcript) {
            assert_eq!(
                error.kind(),
                ErrorKind::WouldBlock,
                "read terminal: {error}"
            );
        }
        assert!(self.transcript.len() < 65536, "excessive terminal output");
        std::str::from_utf8(&self.transcript).unwrap()
    }
}

fn http_client() -> Client {
    Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(8))
        .build()
        .unwrap()
}

enum TerminalStream {
    Stdout,
    Stderr,
}

struct Directory<'a> {
    public_origin: Option<&'a str>,
    endpoints: Value,
    terminal_paths: &'a [&'a str],
}

async fn terminal_key(
    command: &mut Command,
    stream: TerminalStream,
    directory: &Directory<'_>,
    fixed: Option<&str>,
    previous: &str,
) -> Result<String> {
    let mut tty = Terminal::open();
    let redirected = NamedTempFile::new()?;
    let log = redirected.as_file().try_clone()?;
    let slave = tty.slave.try_clone()?;
    match stream {
        TerminalStream::Stdout => command.stdout(slave).stderr(log),
        TerminalStream::Stderr => command.stdout(log).stderr(slave),
    };
    if let Some(public) = directory.public_origin {
        command.env("OPENLYNX_PUBLIC_ORIGIN", public);
    }
    let mut child = Process::spawn(command.args(["--listen", "127.0.0.1:0"]));
    let origin = wait_for("endpoint index on the terminal", || {
        child.assert_running();
        tty.output().lines().find_map(|line| {
            let port: u16 = line
                .strip_prefix("Endpoint index: http://127.0.0.1:")?
                .strip_suffix('/')?
                .parse()
                .ok()?;
            Some(format!("http://127.0.0.1:{port}"))
        })
    });
    let http = http_client();
    let response = http.get(format!("{origin}/readyz")).send().await?;
    assert_eq!(response.status(), 200);
    let response = http.get(format!("{origin}/")).send().await?;
    assert_eq!(response.status(), 200);
    let index: Value = response.json().await?;
    assert_eq!(
        index,
        json!({"origin": directory.public_origin.unwrap_or(&origin), "endpoints": directory.endpoints})
    );

    let output = tty.output();
    let mut printed: Vec<_> = output
        .lines()
        .filter_map(|line| line.split_whitespace().last())
        .filter(|word| word.starts_with("http://") || word.starts_with("https://"))
        .collect();
    let mut expected: Vec<_> = directory
        .terminal_paths
        .iter()
        .map(|path| format!("{origin}{path}"))
        .collect();
    printed.sort_unstable();
    expected.sort_unstable();
    assert_eq!(
        printed, expected,
        "incomplete or duplicate terminal endpoints"
    );
    let keys: Vec<_> = output
        .lines()
        .filter_map(|line| line.strip_prefix("Temporary client key: "))
        .collect();
    let key = match fixed {
        Some(key) => {
            assert!(
                keys.is_empty() && !output.contains("sk-"),
                "unexpected temporary key"
            );
            key
        }
        None => {
            assert_eq!(keys.len(), 1, "expected one temporary client key");
            assert_eq!(
                output.matches("sk-").count(),
                1,
                "temporary key printed twice"
            );
            let hex = keys[0].strip_prefix("sk-").expect("temporary key prefix");
            assert_eq!(hex.len(), 64);
            assert!(
                hex.bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            );
            keys[0]
        }
    }
    .to_owned();
    for secret in [ENV_KEY, YAML_KEY, UPSTREAM_KEY] {
        assert!(
            !output.contains(secret),
            "configured credential on terminal"
        );
    }
    let startup_len = output.len();
    for (candidate, status) in [(key.as_str(), 200), (previous, 401)] {
        let response = http
            .get(format!("{origin}/v1/models"))
            .bearer_auth(candidate)
            .send()
            .await?;
        assert_eq!(response.status(), status);
    }
    child.stop();
    assert_eq!(
        tty.output().len(),
        startup_len,
        "unexpected terminal output after startup"
    );
    assert_eq!(
        redirected.as_file().metadata()?.len(),
        0,
        "redirected stream received output"
    );
    Ok(key)
}

#[tokio::test]
async fn terminal_endpoints_and_client_keys_follow_the_startup_mode() -> Result<()> {
    use TerminalStream::{Stderr, Stdout};
    let home = tempdir()?;
    let home = home.path();
    let chat = Directory {
        public_origin: None,
        endpoints: json!({
            "models": "/v1/models",
            "chat": {
                "chat-completions": {"path": "/v1/chat/completions"},
                "responses": {"path": "/v1/responses"},
                "messages": {"path": "/v1/messages"},
                "generate-content": {
                    "path": "/v1beta/models/{model}:generateContent",
                    "stream": "/v1beta/models/{model}:streamGenerateContent"
                }
            }
        }),
        terminal_paths: &[
            "/",
            "/v1",
            "/v1/models",
            "/v1/chat/completions",
            "/v1/responses",
            "/v1/messages",
            "/v1beta/models/{model}:generateContent",
            "/v1beta/models/{model}:streamGenerateContent",
        ],
    };
    let first = terminal_key(&mut model(home), Stderr, &chat, None, ENV_KEY).await?;
    let second = terminal_key(&mut model(home), Stdout, &chat, None, &first).await?;
    terminal_key(&mut yaml(home, CHAT_YAML), Stderr, &chat, None, &second).await?;
    let mut from_env = yaml(home, CHAT_YAML);
    from_env.env("OPENLYNX_CLIENT_KEY", ENV_KEY);
    terminal_key(&mut from_env, Stderr, &chat, Some(ENV_KEY), &first).await?;

    let mixed = "
models:
  - {id: vector-a, api_base: http://127.0.0.1:1/v1/embeddings, api_key: env.OPENLYNX_API_KEY}
  - {id: vector-b, api_base: http://127.0.0.1:1/v1/embeddings, api_key: env.OPENLYNX_API_KEY}
mcps:
  - {id: docs, url: http://127.0.0.1:1/tools, allowed_tools: [read]}
keys: [{id: local, key: env.OPENLYNX_SMOKE_CLIENT_KEY}]
";
    let vectors_and_tools = Directory {
        public_origin: Some("https://gw.test:8443"),
        endpoints: json!({
            "models": "/v1/models",
            "embedding": {"embeddings": {"path": "/v1/embeddings"}},
            "mcp": "/mcp/{id}"
        }),
        terminal_paths: &["/", "/v1", "/v1/models", "/v1/embeddings", "/mcp/docs"],
    };
    terminal_key(
        &mut yaml(home, mixed),
        Stderr,
        &vectors_and_tools,
        Some(YAML_KEY),
        &first,
    )
    .await?;
    assert!(!home.join(".openlynx").exists());
    Ok(())
}

#[test]
fn headless_startup_rejects_a_non_utf8_client_key_without_printing_it() -> Result<()> {
    let profile = tempdir()?;
    let home = profile.path();
    let data = home.join(".openlynx");
    fs::create_dir(&data)?;
    fs::set_permissions(&data, fs::Permissions::from_mode(0o700))?;
    let legacy = data.join("client.key");
    fs::write(&legacy, "legacy-test-key\n")?;
    fs::set_permissions(&legacy, fs::Permissions::from_mode(0o600))?;
    for mut command in [yaml(home, CHAT_YAML), model(home)] {
        let stdout = NamedTempFile::new()?;
        let stderr = NamedTempFile::new()?;
        let mut child = Process::spawn(
            command
                .args(["--listen", "127.0.0.1:0"])
                .env(
                    "OPENLYNX_CLIENT_KEY",
                    OsStr::from_bytes(b"invalid key marker\xff"),
                )
                .stdout(stdout.as_file().try_clone()?)
                .stderr(stderr.as_file().try_clone()?),
        );
        assert!(!child.wait().success());
        let errors = fs::read(stderr.path())?;
        assert!(String::from_utf8_lossy(&errors).contains("invalid client key"));
        for bytes in [fs::read(stdout.path())?, errors] {
            let text = String::from_utf8_lossy(&bytes);
            for secret in ["invalid key marker", UPSTREAM_KEY, "sk-"] {
                assert!(!text.contains(secret), "credential on a redirected stream");
            }
        }
    }
    assert_eq!(fs::read_dir(&data)?.count(), 1);
    assert_eq!(fs::read_to_string(legacy)?, "legacy-test-key\n");
    Ok(())
}

fn sqlite_command(home: &Path, database: Option<&Path>) -> Command {
    let mut command = command(home);
    if let Some(database) = database {
        command.env("OPENLYNX_DATABASE", database);
    }
    command
}

async fn sqlite_gateway(
    http: &Client,
    home: &Path,
    database: Option<&Path>,
) -> Result<(Process, String)> {
    let log = NamedTempFile::new()?;
    let mut child = Process::spawn(
        sqlite_command(home, database)
            .args(["--listen", "127.0.0.1:0"])
            .env("RUST_LOG", "openlynx=info")
            .stdout(log.as_file().try_clone()?)
            .stderr(log.as_file().try_clone()?),
    );
    let origin = wait_for("SQLite listener address", || {
        child.assert_running();
        let log = fs::read_to_string(log.path()).unwrap();
        let line = log
            .lines()
            .find(|line| line.contains("Proxy listener started"))?;
        let (_, tail) = line.split_once("127.0.0.1:")?;
        let port: u16 = tail
            .split(|c: char| !c.is_ascii_digit())
            .next()?
            .parse()
            .ok()?;
        Some(format!("http://127.0.0.1:{port}"))
    });
    let ready = http.get(format!("{origin}/readyz")).send().await?;
    assert_eq!(ready.status(), 200);
    Ok((child, origin))
}

fn tty_password(home: &Path, database: Option<&Path>, password: &str) {
    // Drop the controlling terminal before reaping the child if a prompt assertion fails.
    let mut child;
    let mut tty = Terminal::open();
    assert!(
        tcgetattr(&tty.slave)
            .unwrap()
            .local_modes
            .contains(LocalModes::ECHO)
    );
    let mut command = sqlite_command(home, database);
    command
        .args(["console", "passwd"])
        .stdin(tty.slave.try_clone().unwrap())
        .stdout(tty.slave.try_clone().unwrap())
        .stderr(tty.slave.try_clone().unwrap());
    let slave = tty.slave.try_clone().unwrap();
    // rpassword opens /dev/tty. Give the child its own controlling terminal using only syscalls after fork.
    unsafe {
        command.pre_exec(move || {
            setsid()?;
            ioctl_tiocsctty(&slave)?;
            Ok(())
        });
    }
    child = Process::spawn(&mut command);
    drop(command);
    for prompt in ["New console password: ", "Confirm new console password: "] {
        wait_for(prompt, || {
            child.assert_running();
            tty.output().contains(prompt).then_some(())
        });
        wait_for("password echo to be disabled", || {
            child.assert_running();
            (!tcgetattr(&tty.master)
                .unwrap()
                .local_modes
                .contains(LocalModes::ECHO))
            .then_some(())
        });
        writeln!(tty.master, "{password}").unwrap();
    }
    let status = wait_for("password command to exit", || {
        // macOS drains the controlling terminal before its session leader can exit.
        tty.output();
        child.0.try_wait().unwrap()
    });
    assert!(status.success());
    let output = tty.output();
    assert!(output.contains("Console password updated."));
    assert!(!output.contains(password), "terminal echoed a password");
    assert!(
        !output.to_ascii_lowercase().contains("current"),
        "recovery requested the current password"
    );
}

#[tokio::test]
async fn hidden_password_prompts_set_and_replace_the_offline_console_password() -> Result<()> {
    let home = tempdir()?;
    let custom = home.path().join("custom.db");
    let http = http_client();
    for (database, passwords) in [
        (
            None,
            &["first-default-password!", "replacement-password!"][..],
        ),
        (Some(custom.as_path()), &["custom-database-password!"][..]),
    ] {
        let (mut gateway, _) = sqlite_gateway(&http, home.path(), database).await?;
        gateway.stop();
        let mut previous = None;
        for &password in passwords {
            tty_password(home.path(), database, password);
            let (mut gateway, origin) = sqlite_gateway(&http, home.path(), database).await?;
            let session = format!("{origin}/console/api/v1/session");
            if let Some(previous) = previous {
                let response = http
                    .post(&session)
                    .json(&json!({"password": previous}))
                    .send()
                    .await?;
                assert_eq!(response.status(), 401, "replaced password still works");
            }
            let response = http
                .post(&session)
                .json(&json!({"password": password}))
                .send()
                .await?;
            assert_eq!(response.status(), 200);
            assert_eq!(
                response.json::<Value>().await?,
                json!({"password_set": true, "authenticated": true})
            );
            gateway.stop();
            previous = Some(password);
        }
    }
    Ok(())
}
