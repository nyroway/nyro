//! Coordinate durable SQLite saves with local gateway activation.
mod http;

pub(crate) use http::router;

use crate::{bootstrap, client_key, gateway::GatewayRuntime};
use nyro_config::gateway::StoredConfig;
use nyro_control::{
    Error,
    personal::{
        Store,
        resources::{self, Kind},
    },
};
use nyro_kernel::{Candidate, Host};
use serde_json::Value;
use std::sync::Arc;
use tokio::sync::Mutex;

struct Managed {
    store: Option<Store>,
    config: StoredConfig,
    bootstrap_key: Option<String>,
}

pub(crate) struct Console {
    state: Mutex<Managed>,
    application: Arc<bootstrap::Application>,
    host: Arc<Host<GatewayRuntime>>,
}

impl Console {
    pub(crate) async fn open(
        path: &std::path::Path,
        application: Arc<bootstrap::Application>,
        host: Arc<Host<GatewayRuntime>>,
    ) -> anyhow::Result<Arc<Self>> {
        let (mut store, bootstrap_key) = Store::open(path, client_key::generate).await?;
        let config = store.load().await?;
        bootstrap::activate(&host, candidate(&application, &config)?).await?;
        Ok(Arc::new(Self {
            state: Mutex::new(Managed {
                store: Some(store),
                config,
                bootstrap_key,
            }),
            application,
            host,
        }))
    }

    pub(crate) async fn close(&self) -> anyhow::Result<()> {
        let store = self.state.lock().await.store.take();
        if let Some(store) = store {
            store.close().await?;
        }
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
            let Managed {
                store,
                config,
                bootstrap_key,
            } = &mut *state;
            let db = store.as_mut().ok_or(Error::Storage)?;
            let mut next = config.clone();
            let response =
                resources::edit(&mut next, kind, id.as_deref(), body, client_key::generate)?;
            let runtime = candidate(&self.application, &next)?;
            if let Err(error) = db.save(&next).await {
                if matches!(error, Error::OutcomeUnknown)
                    && let Some(db) = store.take()
                {
                    let _ = db.close().await;
                }
                return Err(error);
            }
            if bootstrap::activate(&self.host, runtime).await.is_err() {
                // Kernel publication failed, so the preceding generation still serves.
                if db.save(config).await.is_err() {
                    if let Some(db) = store.take() {
                        let _ = db.close().await;
                    }
                    return Err(Error::OutcomeUnknown);
                }
                return Err(Error::Storage);
            }
            if let Some(verifier) = bootstrap_key.as_deref().map(nyro_authn::key_digest)
                && !next.keys.values().any(|v| *v == verifier)
            {
                *bootstrap_key = None;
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
        let console = Console::open(&path, app, host.clone()).await.unwrap();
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

        let (mut reopened, new_key) = Store::open(&path, || unreachable!()).await.unwrap();
        assert!(new_key.is_none());
        let config = reopened.load().await.unwrap();
        assert!(config.keys.contains_key("default"));
        assert!(!config.keys.contains_key("unpublished"));
        reopened.close().await.unwrap();
    }
}
