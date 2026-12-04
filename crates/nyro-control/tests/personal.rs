use nyro_config::gateway::{Mcp, Model, Provider};
use nyro_control::personal::{
    Store,
    activity::{LogEntry, LogKind, Settings},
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
    let version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&mut db)
        .await
        .unwrap();
    assert_eq!(version, 3);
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
    assert!(Store::open(&path, || panic!("second owner")).await.is_err());
    store.close().await.unwrap();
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
        api_key: "x".repeat(nyro_config::gateway::MAX_CONFIG_BYTES),
    });
    assert!(store.save(&state).await.is_err());
    assert!(store.load().await.unwrap().providers.is_empty());
    store.close().await.unwrap();
    let mut db = connect(&path).await;
    sqlx::query("INSERT INTO providers VALUES ('oversized', printf('%.*c', 2097152, 'x'))")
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
        nyro_control::private_file::check_private(&file).unwrap();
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
         INSERT INTO providers VALUES ('deepseek', 'secret', 'must survive');",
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
