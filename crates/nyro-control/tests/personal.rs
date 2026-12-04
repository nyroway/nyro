use nyro_config::gateway::{Mcp, Model, Provider};
use nyro_control::personal::Store;
use sqlx::{Connection, SqliteConnection, sqlite::SqliteConnectOptions};
use std::path::Path;

async fn connect(path: &Path) -> SqliteConnection {
    SqliteConnection::connect_with(&SqliteConnectOptions::new().filename(path))
        .await
        .unwrap()
}

#[tokio::test]
async fn default_key_is_shown_once_and_one_owner_persists_only_its_verifier() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let secret = "olx_private-one-time-key";
    let (store, issued) = Store::open(&path, || secret.into()).await.unwrap();
    assert_eq!(issued.as_deref(), Some(secret));
    assert!(Store::open(&path, || panic!("second owner")).await.is_err());
    store.close().await.unwrap();

    let mut db = connect(&path).await;
    let tables: Vec<String> =
        sqlx::query_scalar("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name")
            .fetch_all(&mut db)
            .await
            .unwrap();
    assert_eq!(tables, ["keys", "mcps", "models", "providers"]);
    let (id, bytes): (String, Vec<u8>) = sqlx::query_as("SELECT id, verifier FROM keys")
        .fetch_one(&mut db)
        .await
        .unwrap();
    assert_eq!(id, "default");
    assert_eq!(bytes, nyro_authn::key_digest(secret));
    db.close().await.unwrap();
    let file = std::fs::read(&path).unwrap();
    assert!(!file.windows(secret.len()).any(|v| v == secret.as_bytes()));

    let (store, issued) = Store::open(&path, || panic!("key was already issued"))
        .await
        .unwrap();
    assert!(issued.is_none());
    assert!(
        Store::open(&path, || panic!("second owner of existing database"))
            .await
            .is_err()
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn all_resources_roundtrip_and_invalid_replacement_keeps_the_previous_state() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let (mut store, _) = Store::open(&path, || "first-key".into()).await.unwrap();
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
    state
        .keys
        .insert("secondary".into(), nyro_authn::key_digest("second-key"));
    store.save(&state).await.unwrap();
    store.close().await.unwrap();

    let (mut store, issued) = Store::open(&path, || panic!("reset on reopen"))
        .await
        .unwrap();
    assert!(issued.is_none());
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
    state
        .keys
        .insert("duplicate".into(), nyro_authn::key_digest("second-key"));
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
    let (store, _) = Store::open(&path, || "old-key".into()).await.unwrap();
    store.close().await.unwrap();
    let mut db = connect(&path).await;
    sqlx::query("DELETE FROM keys")
        .execute(&mut db)
        .await
        .unwrap();
    db.close().await.unwrap();
    let (mut store, issued) = Store::open(&path, || "reissued-key".into()).await.unwrap();
    assert_eq!(issued.as_deref(), Some("reissued-key"));
    assert_eq!(
        store.load().await.unwrap().keys["default"],
        nyro_authn::key_digest("reissued-key")
    );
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
async fn refuses_oversize_durable_resources_and_save_before_replacing_rows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.db");
    let (mut store, _) = Store::open(&path, || "valid-key".into()).await.unwrap();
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
    let (store, _) = Store::open(&path, || "secret".into()).await.unwrap();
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
    let (store, _) = Store::open(&path, || "secret".into()).await.unwrap();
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
    let (store, _) = Store::open(&path, || "secret".into()).await.unwrap();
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
    let (store, key) = Store::open(&path, || "valid-retry".into()).await.unwrap();
    assert_eq!(key.as_deref(), Some("valid-retry"));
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
    let (store, issued) = winners.pop().unwrap();
    store.close().await.unwrap();
    let (mut store, again) = Store::open(&path, || panic!("winner's key must survive"))
        .await
        .unwrap();
    assert!(again.is_none());
    assert_eq!(
        store.load().await.unwrap().keys["default"],
        nyro_authn::key_digest(&issued.unwrap())
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn altered_branded_schema_preserves_data_and_refuses_bootstrap() {
    for alter in [
        "ALTER TABLE providers ADD COLUMN notes TEXT;
         INSERT INTO providers VALUES ('deepseek', 'secret', 'must survive');",
        "DROP TABLE keys; CREATE TABLE keys (id TEXT, verifier BLOB) STRICT;",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gateway.db");
        let (store, _) = Store::open(&path, || "original".into()).await.unwrap();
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
