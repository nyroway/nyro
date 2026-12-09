//! SQLite persistence for the personal gateway.
pub mod activity;
pub mod password;
pub mod resources;

use crate::Error;
use openlynx_config::gateway::{
    MAX_CONFIG_BYTES, Mcp, Model, Provider, StoredConfig, validate_client_key,
};
use sqlx::{
    Connection, Sqlite, SqliteConnection, Transaction,
    sqlite::{SqliteConnectOptions, SqliteLockingMode, SqliteSynchronous},
};
use std::{fs, io, path::Path, time::Duration};

pub const MAX_CATALOG_BYTES: usize = 1_048_576;

const APPLICATION_ID: i64 = 0x4f4c5958; // OLYX
const VERSION: i64 = 7;
const PROVIDERS_V5: &str =
    "CREATE TABLE providers (id TEXT PRIMARY KEY, api_key TEXT NOT NULL) STRICT";
const PROVIDERS_V6: &str = "CREATE TABLE providers (id TEXT PRIMARY KEY, api_key TEXT NOT NULL, api_base TEXT, auth TEXT) STRICT";
const SETTINGS_V3: &str = "CREATE TABLE settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    log_retention_days INTEGER NOT NULL DEFAULT 7 CHECK (log_retention_days BETWEEN 1 AND 4294967295)
) STRICT";
// SQLite preserves the line break when ALTER TABLE appends these columns.
const SETTINGS_V4: &str = "CREATE TABLE settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    log_retention_days INTEGER NOT NULL DEFAULT 7 CHECK (log_retention_days BETWEEN 1 AND 4294967295)
, console_password_hash TEXT) STRICT";
const SCHEMA: [&str; 8] = [
    "CREATE TABLE providers (id TEXT PRIMARY KEY, api_key TEXT NOT NULL, api_base TEXT, auth TEXT, name TEXT) STRICT",
    "CREATE TABLE models (id TEXT PRIMARY KEY, api_base TEXT, api_key TEXT) STRICT",
    "CREATE TABLE mcps (
    id TEXT PRIMARY KEY, url TEXT NOT NULL, api_key TEXT, allowed_tools TEXT NOT NULL
) STRICT",
    "CREATE TABLE keys (
    id TEXT PRIMARY KEY, secret TEXT NOT NULL UNIQUE CHECK (length(secret) > 0)
) STRICT",
    "CREATE TABLE logs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL CHECK (kind IN ('llm', 'mcp')),
    timestamp_ms INTEGER NOT NULL, duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),
    status INTEGER NOT NULL CHECK (status BETWEEN 0 AND 65535), outcome TEXT NOT NULL,
    model TEXT, protocol TEXT, usage_state TEXT,
    input_tokens INTEGER CHECK (input_tokens >= 0), output_tokens INTEGER CHECK (output_tokens >= 0),
    total_tokens INTEGER CHECK (total_tokens >= 0), service TEXT, method TEXT, tool TEXT
) STRICT",
    "CREATE TABLE settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    log_retention_days INTEGER NOT NULL DEFAULT 7 CHECK (log_retention_days BETWEEN 1 AND 4294967295)
, console_password_hash TEXT, provider_catalog TEXT) STRICT",
    "CREATE INDEX logs_timestamp ON logs(timestamp_ms)",
    "CREATE INDEX logs_kind_id ON logs(kind, id)",
];

pub struct Store {
    db: SqliteConnection,
    // A canceled commit can already be durable. Only close/reopen may reconcile it.
    write_pending: bool,
}

impl Store {
    pub async fn open(path: &Path, generate_key: impl FnOnce() -> String) -> Result<Self, Error> {
        Self::open_with(path, Some(generate_key)).await
    }

    /// Acquire an initialized database. Offline password changes upgrade older schemas in their own transaction.
    pub async fn open_existing(path: &Path) -> Result<Self, Error> {
        Self::open_with(path, None::<fn() -> String>).await
    }

    async fn open_with(
        path: &Path,
        generate_key: Option<impl FnOnce() -> String>,
    ) -> Result<Self, Error> {
        let name = path.to_str().ok_or(Error::Storage)?;
        #[cfg(windows)]
        let network_or_device = matches!(path.components().next(),
            Some(std::path::Component::Prefix(prefix)) if !matches!(prefix.kind(),
                std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)));
        #[cfg(not(windows))]
        let network_or_device = name.starts_with("//") || name.starts_with(r"\\");
        if name.is_empty()
            || name == ":memory:"
            || name.starts_with("file:")
            || name.starts_with("sqlite:")
            || name.contains("://")
            || network_or_device
        {
            return Err(Error::Storage);
        }
        let empty = if generate_key.is_some() {
            prepare_file(path)?
        } else {
            if private_metadata(path).map_err(|_| Error::Storage)?.len() == 0 {
                return Err(Error::Schema);
            }
            false
        };
        let options = SqliteConnectOptions::new()
            .filename(path)
            .busy_timeout(Duration::from_millis(150))
            .pragma("trusted_schema", "OFF");
        if !empty {
            // Inspect the main file without journal recovery or creating WAL sidecars on a foreign DB.
            let mut probe =
                SqliteConnection::connect_with(&options.clone().immutable(true).read_only(true))
                    .await
                    .map_err(|_| Error::Schema)?;
            let schema = inspect_schema(&mut probe).await;
            probe.close().await.map_err(|_| Error::Storage)?;
            if schema?.is_none() {
                return Err(Error::Schema);
            }
        }
        prepare_sidecars(path)?;
        // An existing WAL database needs exclusive mode before its first read.
        let options = if empty {
            options
        } else {
            options.locking_mode(SqliteLockingMode::Exclusive)
        };
        let options = options.synchronous(SqliteSynchronous::Full);
        #[cfg(windows)]
        let options = options.journal_mode(sqlx::sqlite::SqliteJournalMode::Truncate);
        let mut db = SqliteConnection::connect_with(&options)
            .await
            .map_err(opening_error)?;
        match initialize(&mut db, empty, generate_key).await {
            Ok(()) => Ok(Self {
                db,
                write_pending: false,
            }),
            Err(error) => {
                db.close().await.map_err(|_| Error::Storage)?;
                Err(error)
            }
        }
    }

    fn ensure_ready(&self) -> Result<(), Error> {
        if self.write_pending {
            return Err(Error::OutcomeUnknown);
        }
        Ok(())
    }

    pub async fn load(&mut self) -> Result<StoredConfig, Error> {
        self.ensure_ready()?;
        read(&mut self.db).await
    }

    pub async fn save(&mut self, state: &StoredConfig) -> Result<(), Error> {
        self.ensure_ready()?;
        state.compile().map_err(|_| Error::Invalid)?;
        self.write_pending = true;
        let result = replace(&mut self.db, state).await;
        self.write_pending = matches!(result, Err(Error::OutcomeUnknown));
        result
    }

    /// Missing, oversized or non-UTF-8 snapshots return `None`.
    pub async fn provider_catalog(&mut self) -> Result<Option<String>, Error> {
        self.ensure_ready()?;
        if inspect_schema(&mut self.db).await?.ok_or(Error::Schema)? < 5 {
            return Ok(None);
        }
        let result = sqlx::query_scalar(
            "SELECT CASE WHEN octet_length(provider_catalog) <= ? THEN provider_catalog END
             FROM settings WHERE id = 1",
        )
        .bind(MAX_CATALOG_BYTES as i64)
        .fetch_one(&mut self.db)
        .await;
        match result {
            Ok(snapshot) => Ok(snapshot),
            Err(sqlx::Error::ColumnDecode { .. }) => Ok(None),
            Err(sqlx::Error::RowNotFound) => Err(Error::Schema),
            Err(_) => Err(Error::Storage),
        }
    }

    /// Persist a snapshot whose catalog format the caller has validated.
    pub async fn set_provider_catalog(&mut self, value: &str) -> Result<(), Error> {
        self.ensure_ready()?;
        if value.len() > MAX_CATALOG_BYTES {
            return Err(Error::InvalidResource("provider catalog exceeds 1 MiB"));
        }
        self.update_text_setting(
            "UPDATE settings SET provider_catalog = ? WHERE id = 1",
            Some(value),
        )
        .await
    }

    async fn update_text_setting(
        &mut self,
        statement: &'static str,
        value: Option<&str>,
    ) -> Result<(), Error> {
        let mut tx = self
            .db
            .begin_with("BEGIN EXCLUSIVE")
            .await
            .map_err(|_| Error::Storage)?;
        let version = inspect_schema(&mut tx).await?.ok_or(Error::Schema)?;
        upgrade(&mut tx, version).await?;
        let result = sqlx::query(statement)
            .bind(value)
            .execute(&mut *tx)
            .await
            .map_err(|_| Error::Storage)?;
        if result.rows_affected() != 1 {
            return Err(Error::Schema);
        }
        self.write_pending = true;
        tx.commit().await.map_err(|_| Error::OutcomeUnknown)?;
        self.write_pending = false;
        Ok(())
    }

    pub async fn close(self) -> Result<(), Error> {
        self.db.close().await.map_err(|_| Error::Storage)
    }
}

fn opening_error(error: sqlx::Error) -> Error {
    let code = error
        .as_database_error()
        .and_then(|error| error.code())
        .and_then(|code| code.parse::<i32>().ok());
    // The low byte of an extended SQLite error holds its primary code (BUSY = 5, LOCKED = 6).
    match code.map(|code| code & 0xff) {
        Some(5 | 6) => Error::Busy,
        _ => Error::Storage,
    }
}

fn prepare_file(path: &Path) -> Result<bool, Error> {
    #[cfg(windows)]
    let created = crate::private_file::create_private(path);
    #[cfg(not(windows))]
    let created = {
        let mut options = fs::OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(path)
    };
    match created {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(_) => return Err(Error::Storage),
    }
    Ok(private_metadata(path).map_err(|_| Error::Storage)?.len() == 0)
}

fn prepare_sidecars(path: &Path) -> Result<(), Error> {
    for suffix in ["-journal", "-wal", "-shm"] {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        let sidecar = Path::new(&name);
        #[cfg(windows)]
        if suffix == "-journal" {
            // Windows journals inherit directory ACLs. Truncate and reuse this private file.
            prepare_file(sidecar)?;
            continue;
        }
        match private_metadata(sidecar) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(Error::Storage),
        }
    }
    Ok(())
}

fn private_metadata(path: &Path) -> io::Result<fs::Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.uid() != rustix::process::geteuid().as_raw() || metadata.mode() & 0o077 != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        crate::private_file::check_private(&file)?;
    }
    Ok(metadata)
}

/// An empty, unbranded file has no schema version.
async fn inspect_schema(db: &mut SqliteConnection) -> Result<Option<i64>, Error> {
    // Full replacement must never discard an unknown column or rely on a missing constraint.
    let query = sqlx::query_as(
        "SELECT application_id, user_version, objects, matched
         FROM pragma_application_id(), pragma_user_version(), (
            SELECT count(*) AS objects, count(*) FILTER (
                WHERE (type = 'table' AND sql IN (
                    CASE WHEN user_version < 6 THEN ?11 WHEN user_version = 6 THEN ?12 ELSE ?1 END,
                    ?2, ?3, ?4, ?5,
                    CASE user_version WHEN 3 THEN ?9 WHEN 4 THEN ?10 ELSE ?6 END))
                   OR (type = 'index' AND sql IN (?7, ?8))
            ) AS matched
            FROM sqlite_schema, pragma_user_version() WHERE name NOT GLOB 'sqlite_*'
         )",
    );
    let identity: (i64, i64, i64, i64) = SCHEMA
        .iter()
        .fold(query, |query, ddl| query.bind(*ddl))
        .bind(SETTINGS_V3)
        .bind(SETTINGS_V4)
        .bind(PROVIDERS_V5)
        .bind(PROVIDERS_V6)
        .fetch_one(db)
        .await
        .map_err(|_| Error::Schema)?;
    match identity {
        (0, 0, 0, 0) => Ok(None),
        (APPLICATION_ID, version @ 3..=VERSION, objects, matched)
            if objects == SCHEMA.len() as i64 && matched == objects =>
        {
            Ok(Some(version))
        }
        _ => Err(Error::Schema),
    }
}

async fn initialize(
    db: &mut SqliteConnection,
    empty_file: bool,
    generate_key: Option<impl FnOnce() -> String>,
) -> Result<(), Error> {
    let mut tx = db
        .begin_with("BEGIN EXCLUSIVE")
        .await
        .map_err(opening_error)?;
    if empty_file {
        // Retain the new file's lock only after winning it, so competing starters release shared locks.
        sqlx::query("PRAGMA locking_mode = EXCLUSIVE")
            .execute(&mut *tx)
            .await
            .map_err(|_| Error::Storage)?;
    }
    match inspect_schema(&mut tx).await? {
        None if empty_file => {
            let application_id = format!("PRAGMA application_id = {APPLICATION_ID}");
            let version = format!("PRAGMA user_version = {VERSION}");
            for sql in SCHEMA.into_iter().chain([
                application_id.as_str(),
                version.as_str(),
                "INSERT INTO settings (id) VALUES (1)",
            ]) {
                sqlx::query(sql)
                    .execute(&mut *tx)
                    .await
                    .map_err(|_| Error::Storage)?;
            }
        }
        Some(version) => {
            if version >= 4 {
                password::read(&mut tx).await?;
            }
            if generate_key.is_some() {
                upgrade(&mut tx, version).await?;
            }
        }
        None => return Err(Error::Schema),
    }
    if generate_key.is_some() {
        activity::prune(&mut tx).await?;
    } else {
        activity::retention(&mut tx).await?;
    }
    let mut state = read(&mut tx).await?;
    if state.keys.is_empty()
        && let Some(generate_key) = generate_key
    {
        let key = generate_key();
        validate_client_key(&key).map_err(|_| Error::Invalid)?;
        sqlx::query("INSERT INTO keys (id, secret) VALUES ('default', ?)")
            .bind(&key)
            .execute(&mut *tx)
            .await
            .map_err(|_| Error::Storage)?;
        state.keys.insert("default".into(), key);
    }
    state.compile().map_err(|_| Error::Schema)?;
    tx.commit().await.map_err(|_| Error::OutcomeUnknown)
}

async fn upgrade(tx: &mut Transaction<'_, Sqlite>, from: i64) -> Result<(), Error> {
    let version_pragma = format!("PRAGMA user_version = {VERSION}");
    for (version, statement) in [
        (
            4,
            "ALTER TABLE settings ADD COLUMN console_password_hash TEXT",
        ),
        (5, "ALTER TABLE settings ADD COLUMN provider_catalog TEXT"),
        (6, "ALTER TABLE providers ADD COLUMN api_base TEXT"),
        (6, "ALTER TABLE providers ADD COLUMN auth TEXT"),
        (7, "ALTER TABLE providers ADD COLUMN name TEXT"),
        (VERSION, version_pragma.as_str()),
    ] {
        if from < version {
            sqlx::query(statement)
                .execute(&mut **tx)
                .await
                .map_err(|_| Error::Storage)?;
        }
    }
    Ok(())
}

async fn read(db: &mut SqliteConnection) -> Result<StoredConfig, Error> {
    // Offline password maintenance validates old rows without committing an upgrade.
    let version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&mut *db)
        .await
        .map_err(|_| Error::Schema)?;
    let provider_rows = match version {
        ..=5 => "SELECT id, api_key, NULL AS api_base, NULL AS auth, NULL AS name FROM providers",
        6 => "SELECT id, api_key, api_base, auth, NULL AS name FROM providers",
        _ => "SELECT id, api_key, api_base, auth, name FROM providers",
    };
    // octet_length reads SQLite record headers without materializing oversized text/blob cells.
    // Stop scanning once row envelopes alone exceed the budget, even if every field is empty.
    // A client key is a JSON map entry with four quotes and a colon.
    const MIN_KEY_OVERHEAD: i64 = 5;
    let size_query = format!(
        "SELECT coalesce(sum(bytes), 0) FROM (
            SELECT 16 + coalesce(octet_length(id), 0) + coalesce(octet_length(api_key), 0) +
                   coalesce(octet_length(api_base), 0) + coalesce(octet_length(auth), 0) +
                   coalesce(octet_length(name), 0) AS bytes
            FROM ({provider_rows})
            UNION ALL
            SELECT 16 + coalesce(octet_length(id), 0) + coalesce(octet_length(api_base), 0) +
                   coalesce(octet_length(api_key), 0) FROM models
            UNION ALL
            SELECT 16 + coalesce(octet_length(id), 0) + coalesce(octet_length(url), 0) +
                   coalesce(octet_length(api_key), 0) + coalesce(octet_length(allowed_tools), 0) FROM mcps
            UNION ALL
            SELECT ?1 + coalesce(octet_length(id), 0) + coalesce(octet_length(secret), 0) FROM keys
            LIMIT ?2
        )",
    );
    let lower_bound: i64 = sqlx::query_scalar(&size_query)
        .bind(MIN_KEY_OVERHEAD)
        .bind(MAX_CONFIG_BYTES as i64 / MIN_KEY_OVERHEAD + 1)
        .fetch_one(&mut *db)
        .await
        .map_err(|_| Error::Schema)?;
    if lower_bound > MAX_CONFIG_BYTES as i64 {
        return Err(Error::Schema);
    }
    let mut state = StoredConfig::default();
    let providers_query = format!("{provider_rows} ORDER BY rowid");
    for (id, api_key, api_base, auth, name) in sqlx::query_as(&providers_query)
        .fetch_all(&mut *db)
        .await
        .map_err(|_| Error::Schema)?
    {
        let serialized_auth: Option<String> = auth;
        let auth = serialized_auth
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(|_| Error::Schema)?;
        state.providers.push(Provider {
            id,
            api_key,
            api_base,
            auth,
            name,
        });
    }
    for (id, api_base, api_key) in
        sqlx::query_as("SELECT id, api_base, api_key FROM models ORDER BY rowid")
            .fetch_all(&mut *db)
            .await
            .map_err(|_| Error::Schema)?
    {
        state.models.push(Model {
            id,
            api_base,
            api_key,
        });
    }
    for (id, url, api_key, tools) in sqlx::query_as::<_, (String, String, Option<String>, String)>(
        "SELECT id, url, api_key, allowed_tools FROM mcps ORDER BY rowid",
    )
    .fetch_all(&mut *db)
    .await
    .map_err(|_| Error::Schema)?
    {
        let allowed_tools = serde_json::from_str(&tools).map_err(|_| Error::Schema)?;
        state.mcps.push(Mcp {
            id,
            url,
            api_key,
            allowed_tools,
        });
    }
    state.keys = sqlx::query_as::<_, (String, String)>("SELECT id, secret FROM keys")
        .fetch_all(db)
        .await
        .map_err(|_| Error::Schema)?
        .into_iter()
        .collect();
    state.check_size().map_err(|_| Error::Schema)?;
    Ok(state)
}

async fn replace(db: &mut SqliteConnection, state: &StoredConfig) -> Result<(), Error> {
    let mut tx = db.begin().await.map_err(|_| Error::Storage)?;
    if let Err(error) = write_rows(&mut tx, state).await {
        tx.rollback().await.map_err(|_| Error::OutcomeUnknown)?;
        return Err(error);
    }
    tx.commit().await.map_err(|_| Error::OutcomeUnknown)
}

async fn write_rows(tx: &mut Transaction<'_, Sqlite>, state: &StoredConfig) -> Result<(), Error> {
    let version = inspect_schema(tx).await?.ok_or(Error::Schema)?;
    upgrade(tx, version).await?;
    let db = &mut **tx;
    for sql in [
        "DELETE FROM providers",
        "DELETE FROM models",
        "DELETE FROM mcps",
        "DELETE FROM keys",
    ] {
        sqlx::query(sql)
            .execute(&mut *db)
            .await
            .map_err(|_| Error::Storage)?;
    }
    for p in &state.providers {
        let auth = p
            .auth
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|_| Error::Invalid)?;
        sqlx::query(
            "INSERT INTO providers (id, api_key, api_base, auth, name) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&p.id)
        .bind(&p.api_key)
        .bind(&p.api_base)
        .bind(auth)
        .bind(&p.name)
        .execute(&mut *db)
        .await
        .map_err(|_| Error::Storage)?;
    }
    for m in &state.models {
        sqlx::query("INSERT INTO models (id, api_base, api_key) VALUES (?, ?, ?)")
            .bind(&m.id)
            .bind(&m.api_base)
            .bind(&m.api_key)
            .execute(&mut *db)
            .await
            .map_err(|_| Error::Storage)?;
    }
    for m in &state.mcps {
        let tools = serde_json::to_string(&m.allowed_tools).map_err(|_| Error::Invalid)?;
        sqlx::query("INSERT INTO mcps (id, url, api_key, allowed_tools) VALUES (?, ?, ?, ?)")
            .bind(&m.id)
            .bind(&m.url)
            .bind(&m.api_key)
            .bind(tools)
            .execute(&mut *db)
            .await
            .map_err(|_| Error::Storage)?;
    }
    for (id, secret) in &state.keys {
        sqlx::query("INSERT INTO keys (id, secret) VALUES (?, ?)")
            .bind(id)
            .bind(secret)
            .execute(&mut *db)
            .await
            .map_err(|_| Error::Storage)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqliteOperation;

    async fn pause_on(
        store: &mut Store,
        operation: SqliteOperation,
    ) -> (
        tokio::sync::oneshot::Receiver<()>,
        std::sync::mpsc::Sender<()>,
    ) {
        let (entered, waiting) = tokio::sync::oneshot::channel();
        let mut entered = Some(entered);
        let (resume, paused) = std::sync::mpsc::channel();
        store
            .db
            .lock_handle()
            .await
            .unwrap()
            .set_update_hook(move |update| {
                if update.operation == operation
                    && let Some(entered) = entered.take()
                {
                    let _ = entered.send(());
                    let _ = paused.recv_timeout(Duration::from_secs(5));
                }
            });
        (waiting, resume)
    }

    #[tokio::test]
    async fn cancellation_during_retention_prune_rolls_back_settings_and_rows() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("gateway.db"), || "key".into())
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO logs (kind, timestamp_ms, duration_ms, status, outcome)
             VALUES ('llm', unixepoch('now', '-2 days') * 1000, 12, 200, 'success')",
        )
        .execute(&mut store.db)
        .await
        .unwrap();
        let (waiting, resume) = pause_on(&mut store, SqliteOperation::Delete).await;
        let mut change = Box::pin(store.set_settings(activity::Settings {
            log_retention_days: 1,
        }));
        tokio::select! {
            result = &mut change => panic!("finished before cancellation: {result:?}"),
            result = waiting => result.unwrap(),
        }
        drop(change);
        resume.send(()).unwrap();
        assert_eq!(store.settings().await.unwrap().log_retention_days, 7);
        assert_eq!(store.logs(None, None, 10).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_rejected_offline_password_write_rolls_back_the_v3_upgrade() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gateway.db");
        let mut store = Store::open(&path, || "original".into()).await.unwrap();
        sqlx::raw_sql(&format!(
            "DROP TABLE providers; {PROVIDERS_V5};
             DROP TABLE settings; {SETTINGS_V3};
             INSERT INTO settings (id) VALUES (1); PRAGMA user_version = 3"
        ))
        .execute(&mut store.db)
        .await
        .unwrap();
        store.close().await.unwrap();
        let before = fs::read(&path).unwrap();
        let mut store = Store::open_existing(&path).await.unwrap();
        sqlx::query("CREATE TEMP TRIGGER reject BEFORE UPDATE ON settings BEGIN SELECT RAISE(ABORT, 'test failure'); END")
            .execute(&mut store.db).await.unwrap();
        assert!(matches!(
            store.set_console_password(None).await,
            Err(Error::Storage)
        ));
        store.close().await.unwrap();
        assert!(
            fs::read(&path).unwrap() == before,
            "a failed password write committed the upgrade"
        );
    }

    #[tokio::test]
    async fn a_sql_failure_during_catalog_replacement_preserves_the_previous_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("gateway.db"), || "client-key".into())
            .await
            .unwrap();
        store.set_provider_catalog("{}").await.unwrap();
        sqlx::query(
            "CREATE TEMP TRIGGER reject AFTER UPDATE OF provider_catalog ON settings
             WHEN new.provider_catalog = '[]' BEGIN SELECT RAISE(FAIL, 'test failure'); END",
        )
        .execute(&mut store.db)
        .await
        .unwrap();
        assert!(matches!(
            store.set_provider_catalog("[]").await,
            Err(Error::Storage)
        ));
        assert_eq!(
            store.provider_catalog().await.unwrap().as_deref(),
            Some("{}")
        );
        store.set_provider_catalog("[1]").await.unwrap();
        assert_eq!(
            store.provider_catalog().await.unwrap().as_deref(),
            Some("[1]")
        );
    }

    #[tokio::test]
    async fn rejected_sql_insert_rolls_back_prior_deletes_and_the_store_can_retry() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("gateway.db"), || "original".into())
            .await
            .unwrap();
        let original = store.load().await.unwrap();
        let mut next = original.clone();
        next.keys.clear();
        next.keys.insert("replacement".into(), "new-secret".into());
        // A temporary trigger injects a real SQLite error after every table was cleared.
        sqlx::query("CREATE TEMP TRIGGER reject BEFORE INSERT ON keys BEGIN SELECT RAISE(ABORT, 'test failure'); END")
            .execute(&mut store.db).await.unwrap();
        assert!(matches!(store.save(&next).await, Err(Error::Storage)));
        assert_eq!(store.load().await.unwrap().keys, original.keys);
        sqlx::query("DROP TRIGGER reject")
            .execute(&mut store.db)
            .await
            .unwrap();
        store.save(&next).await.unwrap();
        assert_eq!(store.load().await.unwrap().keys, next.keys);
        store.close().await.unwrap();
    }

    #[tokio::test]
    async fn cancel_during_insert_closes_cleanly_and_leaves_the_original_generation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gateway.db");
        let mut store = Store::open(&path, || "original".into()).await.unwrap();
        let original = store.load().await.unwrap();
        let mut next = original.clone();
        next.keys.insert("later".into(), "not-committed".into());

        let (waiting, resume) = pause_on(&mut store, SqliteOperation::Insert).await;
        let mut save = Box::pin(store.save(&next));
        fn require_send(_: &impl Send) {}
        require_send(&save);
        tokio::select! {
            result = &mut save => panic!("save finished before cancellation: {result:?}"),
            result = waiting => result.unwrap(),
        }
        drop(save);
        resume.send(()).unwrap();
        assert!(matches!(store.load().await, Err(Error::OutcomeUnknown)));
        store.close().await.unwrap();
        let mut store = Store::open(&path, || panic!("original key exists"))
            .await
            .unwrap();

        assert_eq!(store.load().await.unwrap().keys, original.keys);
        store.close().await.unwrap();
    }
}
