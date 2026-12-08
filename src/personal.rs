//! Coordinate durable SQLite saves with local gateway activation.
mod catalog;
mod database;
mod http;
mod logs;
mod session;
mod web;

use database::Database;
pub(crate) use http::mount;
pub(crate) use logs::Recorder;

use crate::{bootstrap, client_key, gateway::GatewayRuntime};
use anyhow::Context;
use openlynx_config::gateway::StoredConfig;
use openlynx_control::{
    Error,
    personal::{
        Store,
        resources::{self, Kind},
    },
};
use openlynx_kernel::{Candidate, Host};
use serde_json::Value;
use std::{path::PathBuf, sync::Arc};
use tokio::sync::Mutex;

pub(crate) fn default_database_path() -> anyhow::Result<PathBuf> {
    Ok(std::env::home_dir()
        .context("could not find the user home directory")?
        .join(".openlynx")
        .join("openlynx.db"))
}

pub(crate) fn prepare_default_database() -> anyhow::Result<PathBuf> {
    let path = default_database_path()?;
    let directory = path.parent().context("invalid default database path")?;
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        builder.mode(0o700);
        builder.recursive(true).create(directory)?;
        let metadata = std::fs::metadata(directory)?;
        anyhow::ensure!(
            metadata.uid() == rustix::process::geteuid().as_raw() && metadata.mode() & 0o022 == 0,
            "OpenLynx directory must be owned by the current user and writable only by its owner"
        );
    }
    #[cfg(not(unix))]
    builder.recursive(true).create(directory)?;
    Ok(path)
}

struct Managed {
    writable: bool,
    config: StoredConfig,
}

pub(crate) struct Console {
    state: Mutex<Managed>,
    sessions: Mutex<session::Sessions>,
    catalog_refresh: Mutex<()>,
    database: Arc<Database>,
    application: Arc<bootstrap::Application>,
    host: Arc<Host<GatewayRuntime>>,
}

impl Console {
    pub(crate) async fn open(
        path: &std::path::Path,
        application: Arc<bootstrap::Application>,
        host: Arc<Host<GatewayRuntime>>,
        port: u16,
    ) -> anyhow::Result<Arc<Self>> {
        let mut store = Store::open(path, client_key::generate).await?;
        let config = store.load().await?;
        let sessions = session::Sessions::new(store.console_password().await?, port);
        let runtime = candidate(&application, &config)?;
        let database = Database::start(store)?;
        if let Err(error) = bootstrap::activate(&host, runtime).await {
            database.close().await?;
            return Err(error);
        }
        Ok(Arc::new(Self {
            sessions: Mutex::new(sessions),
            catalog_refresh: Mutex::new(()),
            state: Mutex::new(Managed {
                writable: true,
                config,
            }),
            database,
            application,
            host,
        }))
    }

    pub(crate) async fn close(&self) -> anyhow::Result<()> {
        self.state.lock().await.writable = false;
        self.database.close().await?;
        Ok(())
    }

    async fn mutate(
        self: Arc<Self>,
        kind: Kind,
        id: Option<String>,
        body: Option<Value>,
    ) -> Result<Option<Value>, Error> {
        // An accepted write owns both the database commit and runtime activation,
        // even if its HTTP client disconnects between them.
        tokio::spawn(async move {
            let mut state = self.state.lock().await;
            let Managed { writable, config } = &mut *state;
            if !*writable {
                return Err(Error::Storage);
            }
            let db = &self.database;
            let mut next = config.clone();
            let response =
                resources::edit(&mut next, kind, id.as_deref(), body, client_key::generate)?;
            let runtime = candidate(&self.application, &next)?;
            if let Err(error) = db.save(&next).await {
                if matches!(error, Error::OutcomeUnknown) {
                    *writable = false;
                    let _ = db.close().await;
                }
                return Err(error);
            }
            if bootstrap::activate(&self.host, runtime).await.is_err() {
                // Kernel publication failed, so the preceding generation still serves.
                if db.save(config).await.is_err() {
                    *writable = false;
                    let _ = db.close().await;
                    return Err(Error::OutcomeUnknown);
                }
                return Err(Error::Storage);
            }
            *config = next;
            Ok(response)
        })
        .await
        .map_err(|_| Error::Storage)?
    }
}

fn candidate(
    app: &bootstrap::Application,
    config: &StoredConfig,
) -> Result<Candidate<GatewayRuntime>, Error> {
    let compiled = config
        .compile_for_console()
        .map_err(Error::InvalidResource)?;
    Ok(Candidate {
        version: "openlynx-sqlite".into(),
        fingerprint: None,
        value: app.runtime(compiled).map_err(|_| Error::Storage)?,
        components: vec![],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn failed_activation_restores_the_durable_configuration() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("personal.db");
        let host = Arc::new(Host::new(Default::default()));
        let app = Arc::new(bootstrap::Application::new(1).unwrap());
        let console = Console::open(&path, app, host.clone(), 19530)
            .await
            .unwrap();
        host.shutdown().await.unwrap();
        let result = console
            .clone()
            .mutate(
                Kind::Keys,
                None,
                Some(json!({"id":"unpublished", "key":"test-secret"})),
            )
            .await;
        assert!(matches!(result, Err(Error::Storage)));
        assert!(
            !console
                .state
                .lock()
                .await
                .config
                .keys
                .contains_key("unpublished")
        );
        console.close().await.unwrap();

        let mut reopened = Store::open(&path, || unreachable!()).await.unwrap();

        let config = reopened.load().await.unwrap();
        assert!(config.keys.contains_key("default"));
        assert!(!config.keys.contains_key("unpublished"));
        reopened.close().await.unwrap();
    }
}
