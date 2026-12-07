//! Persistent local credential shared by file-backed and temporary gateways.
use anyhow::{Context, Result, ensure};
#[cfg(windows)]
use openlynx_control::private_file as windows;
use rand::{
    distributions::{Alphanumeric, DistString},
    rngs::OsRng,
};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
};

fn default_directory() -> Result<std::path::PathBuf> {
    Ok(std::env::home_dir()
        .context("could not find the user home directory")?
        .join(".openlynx"))
}

pub(crate) fn default_database_path() -> Result<std::path::PathBuf> {
    Ok(default_directory()?.join("openlynx.db"))
}

pub(crate) fn default_database() -> Result<std::path::PathBuf> {
    let path = default_database_path()?;
    let directory = path.parent().context("invalid default database path")?;
    prepare_directory(directory)?;
    Ok(path)
}

pub(crate) fn generate() -> String {
    format!("olx_{}", Alphanumeric.sample_string(&mut OsRng, 43))
}

pub(crate) fn load_default() -> Result<String> {
    let directory = default_directory()?;
    let path = directory.join("client.key");
    let key =
        load_or_create(&directory).with_context(|| format!("could not use {}", path.display()))?;
    tracing::info!(target: "openlynx::serve", path = %path.display(), "Using default client key file");
    Ok(key)
}

fn load_or_create(directory: &Path) -> Result<String> {
    prepare_directory(directory)?;
    let path = directory.join("client.key");
    match open_key(&path) {
        Ok(file) => return read_key(file),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }

    let key = generate();
    // Publish a fully written private file. Concurrent first starts read the winner's key.
    #[cfg(windows)]
    let mut temp = tempfile::Builder::new().make_in(directory, windows::create_private)?;
    #[cfg(not(windows))]
    let mut temp = tempfile::NamedTempFile::new_in(directory)?;
    #[cfg(windows)]
    windows::check_private(temp.as_file())?;
    writeln!(temp, "{key}")?;
    temp.as_file().sync_all()?;
    match temp.persist_noclobber(&path) {
        Ok(_) => Ok(key),
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => read_key(open_key(&path)?),
        Err(e) => Err(e.error.into()),
    }
}

fn prepare_directory(directory: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        builder.mode(0o700);
        builder.recursive(true).create(directory)?;
        let metadata = fs::metadata(directory)?;
        ensure!(
            metadata.uid() == rustix::process::geteuid().as_raw() && metadata.mode() & 0o022 == 0,
            "OpenLynx directory must be owned by the current user and writable only by its owner"
        );
    }
    #[cfg(not(unix))]
    builder.recursive(true).create(directory)?;

    Ok(())
}

fn open_key(path: &Path) -> io::Result<File> {
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    options.open(path)
}

fn read_key(file: File) -> Result<String> {
    let metadata = file.metadata()?;
    #[cfg(windows)]
    windows::check_private(&file)?;
    ensure!(
        metadata.is_file() && metadata.len() <= 1024,
        "invalid default client key file"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(
            metadata.uid() == rustix::process::geteuid().as_raw() && metadata.mode() & 0o077 == 0,
            "client key must be owned by the current user with owner-only permissions"
        );
    }
    let mut value = String::new();
    file.take(1025).read_to_string(&mut value)?;
    let key = value.trim_end_matches(['\r', '\n']);
    ensure!(
        value.len() <= 1024 && !key.is_empty() && key.bytes().all(|b| b.is_ascii_graphic()),
        "invalid default client key file"
    );
    Ok(key.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_first_starts_and_restarts_share_one_private_key() {
        let tmp = tempfile::tempdir().unwrap();
        let directory = tmp.path().join(".openlynx");
        let keys = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..8)
                .map(|_| scope.spawn(|| load_or_create(&directory).unwrap()))
                .collect();
            threads
                .into_iter()
                .map(|t| t.join().unwrap())
                .collect::<Vec<_>>()
        });
        let key = load_or_create(&directory).unwrap();
        assert!(key.len() >= 43 && keys.iter().all(|k| k == &key));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let path = directory.join("client.key");
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            assert!(load_or_create(&directory).is_err());
        }
    }
}
