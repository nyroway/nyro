use openlynx_config::gateway::{MAX_CONFIG_BYTES, Mcp, Model, Provider};
use openlynx_control::personal::{
    MAX_CATALOG_BYTES, Store,
    activity::{LogEntry, LogKind, Settings},
    password::ConsolePassword,
};
use sqlx::{Connection, SqliteConnection, sqlite::SqliteConnectOptions};
use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

async fn connect(path: &Path) -> SqliteConnection {
    SqliteConnection::connect_with(&SqliteConnectOptions::new().filename(path))
        .await
        .unwrap()
}

#[tokio::test]
async fn default_key_survives_restart_under_exclusive_ownership() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let secret = "olx_private-test-key";
    let store = Store::open(&path, || secret.into()).await.unwrap();
    assert!(Store::open(&path, || panic!("second owner")).await.is_err());
    store.close().await.unwrap();

    let mut db = connect(&path).await;
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT GLOB 'sqlite_*' ORDER BY name",
    )
    .fetch_all(&mut db)
    .await
    .unwrap();
    assert_eq!(
        tables,
        ["keys", "logs", "mcps", "models", "providers", "settings"]
    );
    let application_id: i64 = sqlx::query_scalar("PRAGMA application_id")
        .fetch_one(&mut db)
        .await
        .unwrap();
    assert_eq!(application_id, 0x4f4c5958);
    let version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&mut db)
        .await
        .unwrap();
    assert_eq!(version, 7);
    let (id, saved): (String, String) = sqlx::query_as("SELECT id, secret FROM keys")
        .fetch_one(&mut db)
        .await
        .unwrap();
    assert_eq!(id, "default");
    assert_eq!(saved, secret);
    db.close().await.unwrap();

    let mut store = Store::open(&path, || panic!("a saved key already exists"))
        .await
        .unwrap();
    assert_eq!(store.load().await.unwrap().keys["default"], secret);

    assert!(
        Store::open(&path, || panic!("second owner of existing database"))
            .await
            .is_err()
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn one_owner_holds_an_existing_wal_database() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let store = Store::open(&path, || "first-key".into()).await.unwrap();
    store.close().await.unwrap();
    let mut db = connect(&path).await;
    sqlx::query("PRAGMA journal_mode = WAL")
        .execute(&mut db)
        .await
        .unwrap();
    db.close().await.unwrap();
    let store = Store::open(&path, || panic!("durable key")).await.unwrap();
    assert!(matches!(
        Store::open_existing(&path).await,
        Err(openlynx_control::Error::Busy)
    ));
    store.close().await.unwrap();
}

// The exact provider and settings tables stored by the version 3 personal gateway.
const V3_TABLES: &str = "DROP TABLE providers;
CREATE TABLE providers (id TEXT PRIMARY KEY, api_key TEXT NOT NULL) STRICT;
INSERT INTO providers VALUES ('deepseek', 'saved-provider');
DROP TABLE settings;
CREATE TABLE settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    log_retention_days INTEGER NOT NULL DEFAULT 7 CHECK (log_retention_days BETWEEN 1 AND 4294967295)
) STRICT;
INSERT INTO settings VALUES (1, 14);
PRAGMA user_version = 3;";

const V4_PASSWORD_HASH: &str = "$argon2id$v=19$m=19456,t=2,p=1$MTIzNDU2Nzg5MGFiY2RlZg$w5wHsi+nlWg2ORopGM3jZpgso0nLZJYc+ZLd6hxF5r8";
const V5_CATALOG: &str = r#"[
    {"id":"anthropic","name":"Anthropic","models":["claude"]},
    {"id":"deepseek","name":"DeepSeek","models":["chat"]},
    {"id":"google","name":"Google","models":["gemini"]},
    {"id":"openai","name":"OpenAI","models":["gpt"]},
    {"id":"openrouter","name":"OpenRouter","models":["team/model"]}
]"#;

async fn legacy_database(path: &Path, version: i64) -> SqliteConnection {
    Store::open(path, || "original-key".into())
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
    let mut db = connect(path).await;
    sqlx::raw_sql(V3_TABLES).execute(&mut db).await.unwrap();
    if version >= 4 {
        sqlx::raw_sql(
            "ALTER TABLE settings ADD COLUMN console_password_hash TEXT; PRAGMA user_version = 4",
        )
        .execute(&mut db)
        .await
        .unwrap();
        sqlx::query("UPDATE settings SET console_password_hash = ? WHERE id = 1")
            .bind(V4_PASSWORD_HASH)
            .execute(&mut db)
            .await
            .unwrap();
    }
    if version >= 5 {
        sqlx::raw_sql(
            "ALTER TABLE settings ADD COLUMN provider_catalog TEXT; PRAGMA user_version = 5",
        )
        .execute(&mut db)
        .await
        .unwrap();
        sqlx::query("UPDATE settings SET provider_catalog = ? WHERE id = 1")
            .bind(V5_CATALOG)
            .execute(&mut db)
            .await
            .unwrap();
    }
    if version == 6 {
        sqlx::raw_sql(r#"ALTER TABLE providers ADD COLUMN api_base TEXT;
            ALTER TABLE providers ADD COLUMN auth TEXT;
            INSERT INTO providers VALUES ('team', 'saved-team-key', 'https://team.test/v1/chat/completions',
                '{"type":"header","name":"x-team-key"}');
            INSERT INTO models VALUES ('team/private', NULL, NULL);
            PRAGMA user_version = 6"#)
            .execute(&mut db).await.unwrap();
    }
    db
}

#[tokio::test]
async fn upgrades_legacy_databases_without_replacing_resources_history_or_credentials() {
    for version in [3, 4, 5, 6] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gateway.db");
        let mut db = legacy_database(&path, version).await;
        sqlx::raw_sql(
            "INSERT INTO models VALUES ('deepseek/chat', NULL, NULL);
             INSERT INTO mcps VALUES ('tools', 'https://example.test/mcp', 'saved-mcp', '[\"search\"]');
             INSERT INTO logs (id, kind, timestamp_ms, duration_ms, status, outcome)
                 VALUES (91, 'llm', unixepoch('now') * 1000, 12, 200, 'success');",
        )
        .execute(&mut db)
        .await
        .unwrap();
        db.close().await.unwrap();

        let mut store = Store::open(&path, || panic!("existing keys must survive"))
            .await
            .unwrap();
        let state = store.load().await.unwrap();
        assert_eq!(state.keys["default"], "original-key");
        assert_eq!(
            serde_json::to_value(&state.providers[0]).unwrap(),
            serde_json::json!({"id": "deepseek", "api_key": "saved-provider"})
        );
        assert!(state.models.iter().any(|m| m.id == "deepseek/chat"));
        if version == 6 {
            assert!(state.models.iter().any(|m| m.id == "team/private"));
            assert_eq!(
                serde_json::to_value(&state.providers[1]).unwrap(),
                serde_json::json!({"id": "team", "api_key": "saved-team-key",
                    "api_base": "https://team.test/v1/chat/completions",
                    "auth": {"type": "header", "name": "x-team-key"}})
            );
        }
        assert_eq!(state.mcps[0].api_key.as_deref(), Some("saved-mcp"));
        assert_eq!(store.logs(None, None, 1).await.unwrap()[0].id, 91);
        assert_eq!(store.settings().await.unwrap().log_retention_days, 14);
        assert_eq!(
            store
                .console_password()
                .await
                .unwrap()
                .is_some_and(|pw| pw.verifies("previous console password")),
            version >= 4
        );
        store.close().await.unwrap();
        let mut db = connect(&path).await;
        let upgraded: i64 = sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(&mut db)
            .await
            .unwrap();
        assert_eq!(upgraded, 7);
        let columns: (Option<String>, Option<String>, Option<String>) =
            sqlx::query_as("SELECT api_base, auth, name FROM providers WHERE id = 'deepseek'")
                .fetch_one(&mut db)
                .await
                .unwrap();
        assert_eq!(columns, (None, None, None));
        let (password, catalog): (Option<String>, Option<String>) =
            sqlx::query_as("SELECT console_password_hash, provider_catalog FROM settings")
                .fetch_one(&mut db)
                .await
                .unwrap();
        assert_eq!(
            password.as_deref(),
            (version >= 4).then_some(V4_PASSWORD_HASH)
        );
        assert_eq!(catalog.as_deref(), (version >= 5).then_some(V5_CATALOG));
        db.close().await.unwrap();
        Store::open(&path, || unreachable!())
            .await
            .unwrap()
            .close()
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn a_failed_upgrade_preserves_the_original_database() {
    for (version, damage) in [
        (
            3,
            "INSERT INTO mcps VALUES ('broken', 'https://example.test/mcp', NULL, 'not JSON')",
        ),
        (3, "ALTER TABLE settings ADD COLUMN other TEXT"),
        (3, "PRAGMA user_version = 2"),
        (4, "UPDATE settings SET console_password_hash = 'invalid'"),
        (4, "ALTER TABLE settings ADD COLUMN provider_catalog BLOB"),
        (4, "PRAGMA user_version = 5"),
        (5, "ALTER TABLE providers ADD COLUMN auth TEXT"),
        (5, "PRAGMA user_version = 6"),
        (5, "INSERT INTO models VALUES ('unknown/chat', NULL, NULL)"),
        (6, "ALTER TABLE providers ADD COLUMN name BLOB"),
        (6, "PRAGMA user_version = 7"),
        (6, "UPDATE providers SET auth = 'null' WHERE id = 'team'"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gateway.db");
        let mut db = legacy_database(&path, version).await;
        sqlx::raw_sql(damage).execute(&mut db).await.unwrap();
        db.close().await.unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(matches!(
            Store::open_existing(&path).await,
            Err(openlynx_control::Error::Schema)
        ));
        assert!(matches!(
            Store::open(&path, || unreachable!()).await,
            Err(openlynx_control::Error::Schema)
        ));
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}

#[tokio::test]
async fn offline_maintenance_only_upgrades_when_setting_or_clearing_the_password() {
    let replacement = ConsolePassword::hash("offline fixture").unwrap();
    for version in [3, 4, 5, 6] {
        for password in [None, Some(&replacement)] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("gateway.db");
            legacy_database(&path, version).await.close().await.unwrap();
            let before = std::fs::read(&path).unwrap();
            let mut store = Store::open_existing(&path).await.unwrap();
            assert_eq!(
                store.load().await.unwrap().providers[0].api_key,
                "saved-provider"
            );
            assert_eq!(
                store.provider_catalog().await.unwrap().as_deref(),
                (version >= 5).then_some(V5_CATALOG)
            );
            assert_eq!(
                store.console_password().await.unwrap().is_some(),
                version >= 4
            );
            assert!(matches!(
                Store::open_existing(&path).await,
                Err(openlynx_control::Error::Busy)
            ));
            store.close().await.unwrap();
            assert!(
                std::fs::read(&path).unwrap() == before,
                "cancelled offline maintenance changed v{version}"
            );

            let mut store = Store::open_existing(&path).await.unwrap();
            store.set_console_password(password).await.unwrap();
            let saved = store.console_password().await.unwrap();
            assert_eq!(
                saved.is_some_and(|hash| hash.verifies("offline fixture")),
                password.is_some()
            );
            store.close().await.unwrap();

            let mut db = connect(&path).await;
            let row: (i64, i64, bool) = sqlx::query_as(
                "SELECT user_version, log_retention_days, console_password_hash IS NOT NULL
                 FROM pragma_user_version(), settings WHERE id = 1",
            )
            .fetch_one(&mut db)
            .await
            .unwrap();
            assert_eq!(row, (7, 14, password.is_some()));
            db.close().await.unwrap();
        }
    }
}

#[tokio::test]
async fn corrupt_password_verifiers_fail_closed_and_preserve_the_database() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    Store::open(&path, || "original-key".into())
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
    let phc = "$argon2id$v=19$m=19456,t=2,p=1$MTIzNDU2Nzg5MGFiY2RlZg$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    for malformed in [
        String::new(),
        phc.replace("argon2id", "argon2i"),
        phc.replace("v=19", "v=16"),
        phc.replace("19456", "4294967295"),
        phc.replace("t=2", "t=4294967295"),
        phc.replace("p=1", "p=4294967295"),
        phc.replace("m=19456,", ""),
        phc.replace("MTIzNDU2Nzg5MGFiY2RlZg", "aaaaa"),
        phc.rsplit_once('$').unwrap().0.into(),
        "x".repeat(4096),
    ] {
        let mut db = connect(&path).await;
        sqlx::query("UPDATE settings SET console_password_hash = ?")
            .bind(&malformed)
            .execute(&mut db)
            .await
            .unwrap();
        db.close().await.unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(matches!(
            Store::open(&path, || unreachable!()).await,
            Err(openlynx_control::Error::Schema)
        ));
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}

async fn stored_password_hash(path: &Path) -> Option<String> {
    let mut db = connect(path).await;
    let hash = sqlx::query_scalar("SELECT console_password_hash FROM settings WHERE id = 1")
        .fetch_one(&mut db)
        .await
        .unwrap();
    db.close().await.unwrap();
    hash
}

#[tokio::test]
async fn password_changes_only_persist_salted_verifiers_outside_public_settings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let mut store = Store::open(&path, || "client-key".into()).await.unwrap();
    assert!(store.console_password().await.unwrap().is_none());
    let plaintext = " local console fixture ";
    let mut hashes = Vec::new();
    for _ in 0..2 {
        let password = ConsolePassword::hash(plaintext).unwrap();
        store.set_console_password(Some(&password)).await.unwrap();
        let mut state = store.load().await.unwrap();
        state.keys.insert("second".into(), "second-key".into());
        store.save(&state).await.unwrap();
        let settings = store
            .set_settings(Settings {
                log_retention_days: 9,
            })
            .await
            .unwrap();
        assert_eq!(
            serde_json::to_value(settings).unwrap(),
            serde_json::json!({"log_retention_days": 9})
        );
        store.close().await.unwrap();
        let phc = stored_password_hash(&path).await.unwrap();
        assert!(phc.starts_with("$argon2id$v=19$"));
        assert!(!String::from_utf8_lossy(&std::fs::read(&path).unwrap()).contains(plaintext));
        hashes.push(phc);
        store = Store::open_existing(&path).await.unwrap();
        let saved = store.console_password().await.unwrap().unwrap();
        assert!(saved.verifies(plaintext));
        assert!(!saved.verifies(plaintext.trim()));
        assert_eq!(store.load().await.unwrap().keys["second"], "second-key");
    }
    assert_ne!(hashes[0], hashes[1]);
    store.set_console_password(None).await.unwrap();
    store.close().await.unwrap();
    assert!(stored_password_hash(&path).await.is_none());
}

#[tokio::test]
async fn provider_catalog_survives_restarts_public_updates_and_oversized_refreshes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let mut store = Store::open(&path, || "client-key".into()).await.unwrap();
    assert!(store.provider_catalog().await.unwrap().is_none());
    let at_limit = format!("\"{}\"", "é".repeat((1_048_576 - 2) / 2));
    assert_eq!(at_limit.len(), MAX_CATALOG_BYTES);
    store.set_provider_catalog("{}").await.unwrap();
    store.set_provider_catalog(&at_limit).await.unwrap();
    assert!(matches!(
        store.set_provider_catalog(&format!("{at_limit} ")).await,
        Err(openlynx_control::Error::InvalidResource(_))
    ));
    let settings = store
        .set_settings(Settings {
            log_retention_days: 9,
        })
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(settings).unwrap(),
        serde_json::json!({"log_retention_days": 9})
    );
    let mut config = store.load().await.unwrap();
    config.keys.insert("extra".into(), "extra-key".into());
    store.save(&config).await.unwrap();
    store.set_console_password(None).await.unwrap();
    store.close().await.unwrap();

    let mut store = Store::open(&path, || unreachable!()).await.unwrap();
    assert!(store.provider_catalog().await.unwrap().as_deref() == Some(at_limit.as_str()));
    assert_eq!(store.settings().await.unwrap().log_retention_days, 9);
    assert_eq!(store.load().await.unwrap().keys["extra"], "extra-key");
}

#[tokio::test]
async fn unreadable_catalog_cells_fall_back_and_can_be_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    Store::open(&path, || "client-key".into())
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
    for update in [
        "UPDATE settings SET provider_catalog = printf('%.*c', 1048577, 'x')",
        "UPDATE settings SET provider_catalog = CAST(x'ff' AS TEXT)",
    ] {
        let mut db = connect(&path).await;
        sqlx::query(update).execute(&mut db).await.unwrap();
        db.close().await.unwrap();

        let mut store = Store::open(&path, || unreachable!()).await.unwrap();
        assert!(store.provider_catalog().await.unwrap().is_none());
        store.set_provider_catalog("[]").await.unwrap();
        assert_eq!(
            store.provider_catalog().await.unwrap().as_deref(),
            Some("[]")
        );
        store.close().await.unwrap();
    }
}

#[test]
fn passwords_are_limited_by_utf8_bytes() {
    let longest = "é".repeat(512);
    let oversized = format!("{longest}x");
    let hash = ConsolePassword::hash(&longest).unwrap();
    assert!(hash.verifies(&longest));
    for invalid in ["", &oversized] {
        assert!(ConsolePassword::hash(invalid).is_err());
        assert!(!hash.verifies(invalid));
    }
}

#[tokio::test]
async fn maintenance_open_requires_an_idle_initialized_database_and_preserves_rows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    assert!(Store::open_existing(&path).await.is_err());
    assert!(!path.exists());
    let empty = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
    assert!(Store::open_existing(empty.path()).await.is_err());
    assert_eq!(empty.as_file().metadata().unwrap().len(), 0);

    let store = Store::open(&path, || "original-key".into()).await.unwrap();
    assert!(matches!(
        Store::open_existing(&path).await,
        Err(openlynx_control::Error::Busy)
    ));
    store.close().await.unwrap();
    let mut db = connect(&path).await;
    sqlx::query(
        "INSERT INTO logs (kind, timestamp_ms, duration_ms, status, outcome)
                 VALUES ('llm', 0, 0, 200, 'success')",
    )
    .execute(&mut db)
    .await
    .unwrap();
    db.close().await.unwrap();
    Store::open_existing(&path)
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
    let mut db = connect(&path).await;
    let logs: i64 = sqlx::query_scalar("SELECT count(*) FROM logs")
        .fetch_one(&mut db)
        .await
        .unwrap();
    assert_eq!(logs, 1);
    sqlx::query("DELETE FROM keys")
        .execute(&mut db)
        .await
        .unwrap();
    db.close().await.unwrap();
    let before = std::fs::read(&path).unwrap();
    assert!(Store::open_existing(&path).await.is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[tokio::test]
async fn custom_provider_name_edits_preserve_model_bindings_endpoint_and_auth_across_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    legacy_database(&path, 6).await.close().await.unwrap();
    let mut store = Store::open_existing(&path).await.unwrap();
    let mut state = store.load().await.unwrap();
    let providers = serde_json::json!([
        {"id":"deepseek","api_key":"built-in-key"},
        {"id":"native","api_key":"native-key","api_base":"https://native.test/v1/messages"},
        {"id":"team","name":"研发网关","api_key":"header-key","api_base":"https://team.test/v1/chat/completions",
            "auth":{"type":"header","name":"x-team-key"}},
        {"id":"lab","api_key":"bearer-key","api_base":"https://lab.test/v1/responses",
            "auth":{"type":"bearer"}}
    ]);
    state.providers = serde_json::from_value(providers.clone()).unwrap();
    store.save(&state).await.unwrap();
    store.close().await.unwrap();

    let mut db = connect(&path).await;
    let rows: Vec<(String, Option<String>, Option<String>, Option<String>)> =
        sqlx::query_as("SELECT api_key, api_base, auth, name FROM providers ORDER BY rowid")
            .fetch_all(&mut db)
            .await
            .unwrap();
    let expected_rows = providers.as_array().unwrap();
    assert_eq!(rows.len(), expected_rows.len());
    for ((key, endpoint, auth, name), expected) in rows.into_iter().zip(expected_rows) {
        assert_eq!(key, expected["api_key"].as_str().unwrap());
        assert_eq!(endpoint.as_deref(), expected["api_base"].as_str());
        assert_eq!(name.as_deref(), expected["name"].as_str());
        let auth = auth.map(|raw| serde_json::from_str::<serde_json::Value>(&raw).unwrap());
        assert_eq!(auth.as_ref(), expected.get("auth"));
    }
    db.close().await.unwrap();

    let mut store = Store::open(&path, || unreachable!()).await.unwrap();
    let mut loaded = store.load().await.unwrap();
    assert_eq!(serde_json::to_value(&loaded.providers).unwrap(), providers);
    assert_eq!(loaded.models[0].id, "team/private");
    loaded.providers[2].name = Some("Research EU".into());
    store.save(&loaded).await.unwrap();
    store.close().await.unwrap();

    let mut restarted = Store::open(&path, || unreachable!()).await.unwrap();
    let loaded = restarted.load().await.unwrap();
    let mut renamed = providers;
    renamed[2]["name"] = "Research EU".into();
    assert_eq!(serde_json::to_value(&loaded.providers).unwrap(), renamed);
    assert_eq!(loaded.models[0].id, "team/private");
}

#[tokio::test]
async fn malformed_or_oversized_custom_provider_metadata_leaves_the_database_untouched() {
    for (auth, name) in [
        (r#"{"type":"unknown"}"#.to_owned(), None),
        ("null".to_owned(), None),
        (
            r#"{"type":"bearer"}"#.to_owned() + &" ".repeat(MAX_CONFIG_BYTES),
            None,
        ),
        (
            r#"{"type":"bearer"}"#.to_owned(),
            Some("x".repeat(MAX_CONFIG_BYTES)),
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gateway.db");
        Store::open(&path, || "client-key".into())
            .await
            .unwrap()
            .close()
            .await
            .unwrap();
        let mut db = connect(&path).await;
        sqlx::query(
            "INSERT INTO providers (id, api_key, api_base, auth, name)
             VALUES ('team', 'team-key', 'https://team.test/v1/chat/completions', ?, ?)",
        )
        .bind(auth)
        .bind(name)
        .execute(&mut db)
        .await
        .unwrap();
        db.close().await.unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(matches!(
            Store::open_existing(&path).await,
            Err(openlynx_control::Error::Schema)
        ));
        assert!(matches!(
            Store::open(&path, || unreachable!()).await,
            Err(openlynx_control::Error::Schema)
        ));
        assert!(std::fs::read(&path).unwrap() == before);
    }
}

#[tokio::test]
async fn legacy_provider_snapshots_at_the_size_limit_can_be_upgraded_and_reopened() {
    for (version, old_snapshot) in [
        (
            5,
            r#"{"providers":[{"id":"deepseek","api_key":""}],"models":[],"mcps":[],"keys":{"default":"original-key"}}"#,
        ),
        (
            6,
            concat!(
                r#"{"providers":[{"id":"deepseek","api_key":""},"#,
                r#"{"id":"team","api_key":"saved-team-key","api_base":"https://team.test/v1/chat/completions","auth":{"type":"header","name":"x-team-key"}}],"#,
                r#""models":[{"id":"team/private","api_base":null,"api_key":null}],"mcps":[],"keys":{"default":"original-key"}}"#,
            ),
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gateway.db");
        let mut db = legacy_database(&path, version).await;
        let key_len = MAX_CONFIG_BYTES - old_snapshot.len();
        sqlx::query("UPDATE providers SET api_key = printf('%.*c', ?, 'x') WHERE id = 'deepseek'")
            .bind(key_len as i64)
            .execute(&mut db)
            .await
            .unwrap();
        db.close().await.unwrap();

        for _ in 0..2 {
            let mut store = Store::open(&path, || unreachable!()).await.unwrap();
            assert_eq!(
                store.load().await.unwrap().providers[0].api_key.len(),
                key_len
            );
            store.close().await.unwrap();
        }
    }
}

#[tokio::test]
async fn all_resources_roundtrip_and_invalid_replacement_keeps_the_previous_state() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let mut store = Store::open(&path, || "first-key".into()).await.unwrap();
    let mut state = store.load().await.unwrap();
    state.providers.push(Provider {
        id: "deepseek".into(),
        api_key: "env.LITERAL".into(),
        api_base: None,
        auth: None,
        name: None,
    });
    state.models.push(Model {
        id: "deepseek/chat".into(),
        api_base: None,
        api_key: None,
    });
    state.mcps.push(Mcp {
        id: "tools".into(),
        url: "https://example.test/mcp".into(),
        api_key: Some("upstream-mcp-secret".into()),
        allowed_tools: vec!["search".into(), "list".into()],
    });
    state.keys.insert("secondary".into(), "second-key".into());
    store.save(&state).await.unwrap();
    store.close().await.unwrap();

    let mut store = Store::open(&path, || panic!("reset on reopen"))
        .await
        .unwrap();

    let loaded = store.load().await.unwrap();
    assert_eq!(loaded.providers[0].api_key, "env.LITERAL");
    assert_eq!(loaded.models[0].id, "deepseek/chat");
    assert!(loaded.models[0].api_base.is_none());
    assert_eq!(
        loaded.mcps[0].api_key.as_deref(),
        Some("upstream-mcp-secret")
    );
    assert_eq!(loaded.mcps[0].allowed_tools, ["search", "list"]);
    assert_eq!(loaded.keys, state.keys);

    state.providers.clear();
    state.mcps.clear();
    state.keys.insert("duplicate".into(), "second-key".into());
    assert!(store.save(&state).await.is_err());
    let retained = store.load().await.unwrap();
    assert_eq!(retained.providers[0].id, "deepseek");
    assert_eq!(retained.mcps[0].id, "tools");
    assert_eq!(retained.keys, loaded.keys);
    store.close().await.unwrap();
}

#[tokio::test]
async fn valid_empty_key_table_reissues_once_but_corrupt_resources_remain_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let store = Store::open(&path, || "old-key".into()).await.unwrap();
    store.close().await.unwrap();
    let mut db = connect(&path).await;
    sqlx::query("DELETE FROM keys")
        .execute(&mut db)
        .await
        .unwrap();
    db.close().await.unwrap();
    let mut store = Store::open(&path, || "reissued-key".into()).await.unwrap();
    assert_eq!(store.load().await.unwrap().keys["default"], "reissued-key");
    store.close().await.unwrap();

    let mut db = connect(&path).await;
    sqlx::raw_sql("DELETE FROM keys; INSERT INTO mcps VALUES ('broken', 'https://example.test/mcp', NULL, 'not JSON');")
        .execute(&mut db).await.unwrap();
    db.close().await.unwrap();
    let before = std::fs::read(&path).unwrap();
    assert!(
        Store::open(&path, || panic!("corrupt MCP rows"))
            .await
            .is_err()
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[tokio::test]
async fn a_key_snapshot_near_the_size_limit_can_be_reopened() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let mut store = Store::open(&path, || "first-key".into()).await.unwrap();
    let mut state = store.load().await.unwrap();
    let prefix = "x".repeat(4077);
    state.keys = (0..256)
        .map(|i| (format!("k{i:03}"), format!("{prefix}{i:03}")))
        .collect();
    store.save(&state).await.unwrap();
    store.close().await.unwrap();

    let mut store = Store::open(&path, || unreachable!()).await.unwrap();
    assert_eq!(store.load().await.unwrap().keys, state.keys);
    store.close().await.unwrap();
}

#[tokio::test]
async fn refuses_oversize_durable_resources_and_save_before_replacing_rows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let mut store = Store::open(&path, || "valid-key".into()).await.unwrap();
    let mut state = store.load().await.unwrap();
    state.providers.push(Provider {
        id: "deepseek".into(),
        api_key: "x".repeat(MAX_CONFIG_BYTES),
        api_base: None,
        auth: None,
        name: None,
    });
    assert!(store.save(&state).await.is_err());
    assert!(store.load().await.unwrap().providers.is_empty());
    store.close().await.unwrap();
    let mut db = connect(&path).await;
    sqlx::query(
        "INSERT INTO providers (id, api_key) VALUES ('oversized', printf('%.*c', 2097152, 'x'))",
    )
    .execute(&mut db)
    .await
    .unwrap();
    db.close().await.unwrap();
    assert!(
        Store::open(&path, || panic!("key was already issued"))
            .await
            .is_err()
    );
}

#[cfg(unix)]
#[tokio::test]
async fn creates_owner_only_and_refuses_looser_permissions_or_symlinks() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let store = Store::open(&path, || "secret".into()).await.unwrap();
    store.close().await.unwrap();
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let link = dir.path().join("other.db");
    symlink(&path, &link).unwrap();
    assert!(Store::open(&link, || panic!("symlink")).await.is_err());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(
        Store::open(&path, || panic!("open permissions"))
            .await
            .is_err()
    );
}

#[cfg(unix)]
#[tokio::test]
async fn rejects_a_preexisting_public_rollback_journal() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let store = Store::open(&path, || "secret".into()).await.unwrap();
    store.close().await.unwrap();
    let journal = dir.path().join("gateway.db-journal");
    std::fs::write(&journal, [0; 512]).unwrap();
    std::fs::set_permissions(&journal, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(
        Store::open(&path, || panic!("already initialized"))
            .await
            .is_err()
    );
}

#[cfg(windows)]
#[tokio::test]
async fn canonical_local_path_uses_private_acls_for_database_and_journal() {
    let dir = tempfile::tempdir().unwrap();
    let parent = std::fs::canonicalize(dir.path()).unwrap();
    let path = parent.join("gateway.db");
    let store = Store::open(&path, || "secret".into()).await.unwrap();
    for name in ["gateway.db", "gateway.db-journal"] {
        let file = std::fs::File::open(parent.join(name)).unwrap();
        openlynx_control::private_file::check_private(&file).unwrap();
    }
    store.close().await.unwrap();
}

#[tokio::test]
async fn foreign_database_and_future_schema_are_untouched() {
    for setup in [
        "CREATE TABLE keep_me (value TEXT); INSERT INTO keep_me VALUES ('unchanged');",
        "VACUUM;",
        "PRAGMA application_id = 7;",
        "PRAGMA user_version = 3;",
        "PRAGMA application_id = 0x4f4c5958; PRAGMA user_version = 99;",
        "PRAGMA application_id = 0x4f4c5958; PRAGMA user_version = 1; CREATE TABLE keep_me (value TEXT);",
    ] {
        let owned_file = tempfile::NamedTempFile::new().unwrap();
        let path = owned_file.path();
        let mut db = connect(path).await;
        sqlx::raw_sql(setup).execute(&mut db).await.unwrap();
        db.close().await.unwrap();
        let before = std::fs::read(path).unwrap();
        assert!(
            Store::open(path, || panic!("foreign database"))
                .await
                .is_err()
        );
        assert_eq!(std::fs::read(path).unwrap(), before);
    }
}

#[tokio::test]
async fn bootstrap_failure_leaves_no_partial_schema_and_can_be_retried() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    assert!(
        Store::open(&path, || "invalid client key".into())
            .await
            .is_err()
    );
    let mut db = connect(&path).await;
    let tables: i64 = sqlx::query_scalar("SELECT count(*) FROM sqlite_schema")
        .fetch_one(&mut db)
        .await
        .unwrap();
    assert_eq!(tables, 0);
    db.close().await.unwrap();
    let mut store = Store::open(&path, || "valid-retry".into()).await.unwrap();
    assert_eq!(store.load().await.unwrap().keys["default"], "valid-retry");
    store.close().await.unwrap();
}

#[tokio::test]
async fn concurrent_first_starts_have_one_owner_and_one_durable_key() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let start = |secret: &'static str| {
        let path = path.clone();
        tokio::spawn(async move { Store::open(&path, || secret.into()).await })
    };
    let (a, b) = tokio::join!(start("first-key"), start("second-key"));
    let mut winners: Vec<_> = [a.unwrap(), b.unwrap()].into_iter().flatten().collect();
    assert_eq!(winners.len(), 1);
    let mut store = winners.pop().unwrap();
    let winner = store.load().await.unwrap().keys.remove("default").unwrap();
    assert!(matches!(winner.as_str(), "first-key" | "second-key"));
    store.close().await.unwrap();
    let mut store = Store::open(&path, || panic!("winner's key must survive"))
        .await
        .unwrap();

    assert_eq!(store.load().await.unwrap().keys["default"], winner);
    store.close().await.unwrap();
}

#[tokio::test]
async fn altered_branded_schema_preserves_data_and_refuses_bootstrap() {
    for alter in [
        "ALTER TABLE providers ADD COLUMN notes TEXT;
         INSERT INTO providers (id, api_key, notes) VALUES ('deepseek', 'secret', 'must survive');",
        "DROP TABLE keys; CREATE TABLE keys (id TEXT, verifier BLOB) STRICT;",
        "PRAGMA user_version = 2; DROP TABLE keys;
         CREATE TABLE keys (id TEXT PRIMARY KEY, verifier BLOB NOT NULL UNIQUE CHECK (length(verifier) = 32)) STRICT;
         INSERT INTO keys VALUES ('old-key', zeroblob(32));",
        "PRAGMA user_version = 1; DROP TABLE logs; DROP TABLE settings;",
        "ALTER TABLE logs ADD COLUMN payload TEXT;",
        "DELETE FROM settings;",
        "PRAGMA ignore_check_constraints = ON; UPDATE settings SET log_retention_days = 0;",
        "PRAGMA ignore_check_constraints = ON; UPDATE settings SET log_retention_days = 4294967296;",
        "PRAGMA ignore_check_constraints = ON; INSERT INTO settings (id) VALUES (2);",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gateway.db");
        let store = Store::open(&path, || "original".into()).await.unwrap();
        store.close().await.unwrap();
        let mut db = connect(&path).await;
        sqlx::raw_sql(alter).execute(&mut db).await.unwrap();
        db.close().await.unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(
            Store::open(&path, || "must-not-be-issued".into())
                .await
                .is_err()
        );
        assert_eq!(std::fs::read(path).unwrap(), before);
    }
}

const DAY_MS: i64 = 86_400_000;

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

fn llm(timestamp_ms: i64) -> LogEntry {
    LogEntry {
        kind: LogKind::Llm,
        timestamp_ms,
        duration_ms: 32,
        status: 200,
        outcome: "complete".into(),
        model: Some("deepseek/chat".into()),
        protocol: Some("openai_chat".into()),
        usage_state: Some("missing".into()),
        input_tokens: None,
        output_tokens: None,
        total_tokens: None,
        service: None,
        method: None,
        tool: None,
    }
}

#[tokio::test]
async fn activity_pages_filter_by_kind_and_keep_resource_saves_independent() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let mut store = Store::open(&path, || "initial".into()).await.unwrap();
    let now = now_ms();
    let unknown = LogEntry {
        status: 0,
        outcome: "cancelled".into(),
        ..llm(now)
    };
    let mcp = LogEntry {
        kind: LogKind::Mcp,
        timestamp_ms: now,
        duration_ms: 18,
        status: 200,
        outcome: "tool_error".into(),
        model: None,
        protocol: None,
        usage_state: None,
        service: Some("tools".into()),
        method: Some("tools/call".into()),
        tool: Some("search".into()),
        input_tokens: None,
        output_tokens: None,
        total_tokens: None,
    };
    let known = LogEntry {
        usage_state: Some("complete".into()),
        input_tokens: Some(2),
        output_tokens: Some(1),
        total_tokens: Some(3),
        ..llm(now)
    };
    for entry in [&unknown, &mcp, &known] {
        store.append_log(entry).await.unwrap();
    }
    let first = store.logs(None, None, 2).await.unwrap();
    assert_eq!(first[0].entry, known);
    assert_eq!(first[1].entry, mcp);
    assert!(first[0].id > first[1].id);
    let cursor = first[1].id;
    store.append_log(&known).await.unwrap();
    let last = store.logs(None, Some(cursor), 2).await.unwrap();
    assert_eq!(last.len(), 1);
    assert_eq!(last[0].entry, unknown);
    let serialized = serde_json::to_value(&last[0]).unwrap();
    assert_eq!(serialized["kind"], "llm");
    assert_eq!(serialized["id"], last[0].id);
    assert_eq!(
        serialized.get("total_tokens"),
        Some(&serde_json::Value::Null)
    );
    assert_eq!(
        store
            .logs(Some(LogKind::Llm), Some(first[0].id), 1)
            .await
            .unwrap(),
        last
    );
    for limit in [0, 201] {
        assert!(store.logs(None, None, limit).await.is_err());
    }

    let settings = Settings {
        log_retention_days: 10,
    };
    store.set_settings(settings).await.unwrap();
    let mut config = store.load().await.unwrap();
    config.keys.insert("extra".into(), "another-key".into());
    store.save(&config).await.unwrap();
    store.close().await.unwrap();
    let mut store = Store::open(&path, || panic!("key is durable"))
        .await
        .unwrap();
    assert_eq!(store.settings().await.unwrap(), settings);
    assert_eq!(
        store.logs(Some(LogKind::Mcp), None, 200).await.unwrap(),
        [first[1].clone()]
    );
    assert_eq!(store.logs(None, None, 200).await.unwrap().len(), 4);
}

#[tokio::test]
async fn retention_controls_reads_and_physically_prunes_on_update_maintenance_and_open() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let mut store = Store::open(&path, || "key".into()).await.unwrap();
    let now = now_ms();
    assert_eq!(store.settings().await.unwrap().log_retention_days, 7);
    for age in [0, 2, 8] {
        store.append_log(&llm(now - age * DAY_MS)).await.unwrap();
    }
    assert_eq!(store.logs(None, None, 20).await.unwrap().len(), 2);
    assert_eq!(store.log_summary(None).await.unwrap().requests, 2);
    assert!(
        store
            .set_settings(Settings {
                log_retention_days: 0
            })
            .await
            .is_err()
    );
    assert_eq!(store.settings().await.unwrap().log_retention_days, 7);
    store
        .set_settings(Settings {
            log_retention_days: 10,
        })
        .await
        .unwrap();
    assert_eq!(
        store.logs(None, None, 20).await.unwrap().len(),
        2,
        "extending retention must keep expired rows out of history"
    );
    let short = Settings {
        log_retention_days: 1,
    };
    assert_eq!(store.set_settings(short).await.unwrap(), short);
    store
        .set_settings(Settings {
            log_retention_days: u32::MAX,
        })
        .await
        .unwrap();
    assert_eq!(store.logs(None, None, 20).await.unwrap().len(), 1);
    store.set_settings(short).await.unwrap();
    store.append_log(&llm(now - 2 * DAY_MS)).await.unwrap();
    store.prune_logs().await.unwrap();
    store
        .set_settings(Settings {
            log_retention_days: 7,
        })
        .await
        .unwrap();
    assert_eq!(store.logs(None, None, 20).await.unwrap().len(), 1);
    let recent_id = store.logs(None, None, 1).await.unwrap()[0].id;
    store.close().await.unwrap();
    let mut db = connect(&path).await;
    sqlx::query("UPDATE logs SET timestamp_ms = 0")
        .execute(&mut db)
        .await
        .unwrap();
    db.close().await.unwrap();
    let mut store = Store::open(&path, || panic!("key is durable"))
        .await
        .unwrap();
    store.append_log(&llm(now)).await.unwrap();
    assert!(store.logs(None, None, 1).await.unwrap()[0].id > recent_id);
    store.close().await.unwrap();
    let mut db = connect(&path).await;
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM logs")
        .fetch_one(&mut db)
        .await
        .unwrap();
    assert_eq!(rows, 1);
}

#[tokio::test]
async fn summaries_distinguish_unknown_zero_and_overflowing_usage() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("gateway.db"), || "key".into())
        .await
        .unwrap();
    let unknown = llm(now_ms());
    for previous in [0, 1] {
        let summary = store.log_summary(Some(LogKind::Llm)).await.unwrap();
        assert_eq!(summary.requests, previous);
        assert_eq!(summary.requests_with_usage, 0);
        assert_eq!(summary.total_tokens, None);
        store.append_log(&unknown).await.unwrap();
    }
    for (known, count, total) in [(0, 1, Some(0)), (i64::MAX, 2, Some(i64::MAX)), (1, 3, None)] {
        store
            .append_log(&LogEntry {
                total_tokens: Some(known),
                ..unknown.clone()
            })
            .await
            .unwrap();
        let summary = store.log_summary(None).await.unwrap();
        assert_eq!(summary.requests, count + 2);
        assert_eq!(summary.requests_with_usage, count);
        assert_eq!(summary.total_tokens, total);
    }
    assert_eq!(
        store
            .log_summary(Some(LogKind::Mcp))
            .await
            .unwrap()
            .requests,
        0
    );
}
