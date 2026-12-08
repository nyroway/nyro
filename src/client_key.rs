use anyhow::{Context, Result, bail};
use rand::{RngCore, rngs::OsRng};
use std::fmt::Write as _;
use std::io::{self, IsTerminal, Write};

pub(crate) fn generate() -> String {
    const PREFIX: &str = "sk-";
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    let mut key = String::with_capacity(PREFIX.len() + bytes.len() * 2);
    key.push_str(PREFIX);
    for byte in bytes {
        write!(key, "{byte:02x}").expect("writing to a String cannot fail");
    }
    key
}

pub(crate) struct TemporaryKey {
    key: String,
    terminal: Box<dyn Write + Send>,
}

/// Called only when YAML or single-model startup has no explicit client keys.
pub(crate) fn default_key(temporary: &mut Option<TemporaryKey>) -> Result<String> {
    if let Some(value) = std::env::var_os("OPENLYNX_CLIENT_KEY") {
        return value
            .into_string()
            .map_err(|_| anyhow::anyhow!("invalid client key in OPENLYNX_CLIENT_KEY"));
    }

    let terminal: Box<dyn Write + Send> = if io::stderr().is_terminal() {
        Box::new(io::stderr())
    } else if io::stdout().is_terminal() {
        Box::new(io::stdout())
    } else {
        bail!("Set OPENLYNX_CLIENT_KEY or configure YAML keys when running without a terminal");
    };

    let key = generate();
    *temporary = Some(TemporaryKey {
        key: key.clone(),
        terminal,
    });
    Ok(key)
}

impl TemporaryKey {
    pub(crate) fn display(mut self) -> Result<()> {
        writeln!(self.terminal, "Temporary client key: {}", self.key)
            .and_then(|()| self.terminal.flush())
            .context("Could not display the temporary client key")
    }
}
