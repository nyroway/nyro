use anyhow::{Result, ensure};
use rand::{RngCore, rngs::OsRng};
use std::fmt::Write as _;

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

/// Called only when YAML or single-model startup has no explicit client keys.
pub(crate) fn default_key(temporary: &mut Option<String>, has_terminal: bool) -> Result<String> {
    if let Some(value) = std::env::var_os("OPENLYNX_CLIENT_KEY") {
        return value
            .into_string()
            .map_err(|_| anyhow::anyhow!("invalid client key in OPENLYNX_CLIENT_KEY"));
    }

    ensure!(
        has_terminal,
        "Set OPENLYNX_CLIENT_KEY or configure YAML keys when running without a terminal"
    );

    let key = generate();
    *temporary = Some(key.clone());
    Ok(key)
}
