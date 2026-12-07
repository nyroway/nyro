//! Serialize personal SQLite operations in submission order on a dedicated runtime.
use futures::{FutureExt, future::Shared};
use openlynx_config::gateway::StoredConfig;
use openlynx_control::{
    Error,
    personal::{
        Store,
        activity::{Log, LogEntry, LogKind, LogSummary, Settings},
        password::ConsolePassword,
    },
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    runtime::{Builder, Handle, RuntimeFlavor},
    sync::{mpsc, oneshot},
    time::{self, MissedTickBehavior},
};

type Reply<T> = oneshot::Sender<Result<T, Error>>;

enum Command {
    Record(LogEntry),
    Save(StoredConfig, Reply<()>),
    Logs(Option<LogKind>, Option<i64>, u32, Reply<Vec<Log>>),
    Summary(Option<LogKind>, Reply<LogSummary>),
    Settings(Reply<Settings>),
    SetSettings(Settings, Reply<Settings>),
    SetPassword(Option<ConsolePassword>, Reply<()>),
    ProviderCatalog(Reply<Option<String>>),
    SetProviderCatalog(String, Reply<()>),
    Close,
}

pub(crate) struct Database {
    commands: mpsc::Sender<Command>,
    finished: Shared<oneshot::Receiver<bool>>,
    incomplete: Arc<AtomicBool>,
}

impl Database {
    pub(crate) fn start(store: Store) -> anyhow::Result<Arc<Self>> {
        let (commands, receiver) = mpsc::channel(256);
        let (done, finished) = oneshot::channel();
        let (ready, started) = std::sync::mpsc::sync_channel(1);
        let incomplete = Arc::new(AtomicBool::new(false));
        let worker_incomplete = incomplete.clone();
        std::thread::Builder::new()
            .name("openlynx-sqlite".into())
            .spawn(
                move || match Builder::new_current_thread().enable_all().build() {
                    Ok(runtime) => {
                        let _ = ready.send(Ok(()));
                        let result = runtime.block_on(run(store, receiver, &worker_incomplete));
                        let _ = done.send(result.is_ok());
                    }
                    Err(error) => {
                        let _ = ready.send(Err(error));
                    }
                },
            )?;
        started.recv()??;
        Ok(Arc::new(Self {
            commands,
            finished: finished.shared(),
            incomplete,
        }))
    }

    pub(crate) fn record(&self, entry: LogEntry) {
        match self.commands.try_send(Command::Record(entry)) {
            Ok(()) => return,
            Err(mpsc::error::TrySendError::Full(command)) => {
                // A synchronous finalizer cannot yield its parent task to refill Tokio's cooperative budget.
                let wait = || {
                    futures::executor::block_on(tokio::task::unconstrained(
                        self.commands.send(command),
                    ))
                };
                let result = if Handle::try_current()
                    .is_ok_and(|h| h.runtime_flavor() == RuntimeFlavor::MultiThread)
                {
                    tokio::task::block_in_place(wait)
                } else {
                    wait()
                };
                if result.is_ok() {
                    return;
                }
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {}
        }
        self.incomplete.store(true, Ordering::Release);
        tracing::error!("Could not enqueue a completed request after the SQLite worker stopped");
    }

    async fn request<T>(&self, make: impl FnOnce(Reply<T>) -> Command) -> Result<T, Error> {
        let (reply, result) = oneshot::channel();
        let command = make(reply);
        let writes = matches!(
            command,
            Command::Save(..)
                | Command::SetSettings(..)
                | Command::SetPassword(..)
                | Command::SetProviderCatalog(..)
        );
        self.commands
            .send(command)
            .await
            .map_err(|_| Error::Storage)?;
        result.await.map_err(|_| {
            if writes {
                Error::OutcomeUnknown
            } else {
                Error::Storage
            }
        })?
    }

    pub(crate) async fn save(&self, config: &StoredConfig) -> Result<(), Error> {
        self.request(|reply| Command::Save(config.clone(), reply))
            .await
    }

    pub(crate) async fn logs(
        &self,
        kind: Option<LogKind>,
        before: Option<i64>,
        limit: u32,
    ) -> Result<Vec<Log>, Error> {
        self.request(|reply| Command::Logs(kind, before, limit, reply))
            .await
    }

    pub(crate) async fn log_summary(&self, kind: Option<LogKind>) -> Result<LogSummary, Error> {
        self.request(|reply| Command::Summary(kind, reply)).await
    }

    pub(crate) async fn settings(&self) -> Result<Settings, Error> {
        self.request(Command::Settings).await
    }

    pub(crate) async fn set_settings(&self, settings: Settings) -> Result<Settings, Error> {
        self.request(|reply| Command::SetSettings(settings, reply))
            .await
    }

    pub(super) async fn set_password(
        &self,
        password: Option<ConsolePassword>,
    ) -> Result<(), Error> {
        self.request(|reply| Command::SetPassword(password, reply))
            .await
    }

    pub(super) async fn provider_catalog(&self) -> Result<Option<String>, Error> {
        self.request(Command::ProviderCatalog).await
    }

    pub(super) async fn set_provider_catalog(&self, catalog: String) -> Result<(), Error> {
        self.request(|reply| Command::SetProviderCatalog(catalog, reply))
            .await
    }

    pub(crate) async fn close(&self) -> Result<(), Error> {
        let _ = self.commands.send(Command::Close).await;
        if self.finished.clone().await == Ok(true) && !self.incomplete.load(Ordering::Acquire) {
            Ok(())
        } else {
            Err(Error::Storage)
        }
    }
}

async fn run(
    mut store: Store,
    mut commands: mpsc::Receiver<Command>,
    incomplete: &AtomicBool,
) -> Result<(), Error> {
    let hour = Duration::from_secs(3600);
    let mut prune = time::interval_at(time::Instant::now() + hour, hour);
    prune.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        let command = tokio::select! {
            command = commands.recv() => command,
            _ = prune.tick(), if !commands.is_closed() => {
                if let Err(error) = store.prune_logs().await {
                    tracing::error!(%error, "Could not prune request logs");
                }
                continue;
            }
        };
        match command {
            Some(Command::Record(entry)) => {
                if let Err(error) = store.append_log(&entry).await {
                    incomplete.store(true, Ordering::Release);
                    tracing::error!(%error, "Could not persist request log");
                }
            }
            Some(Command::Save(config, reply)) => {
                let _ = reply.send(store.save(&config).await);
            }
            Some(Command::Logs(kind, before, limit, reply)) => {
                let result = if incomplete.load(Ordering::Acquire) {
                    Err(Error::Storage)
                } else {
                    store.logs(kind, before, limit).await
                };
                let _ = reply.send(result);
            }
            Some(Command::Summary(kind, reply)) => {
                let result = if incomplete.load(Ordering::Acquire) {
                    Err(Error::Storage)
                } else {
                    store.log_summary(kind).await
                };
                let _ = reply.send(result);
            }
            Some(Command::Settings(reply)) => {
                let _ = reply.send(store.settings().await);
            }
            Some(Command::SetSettings(settings, reply)) => {
                let _ = reply.send(store.set_settings(settings).await);
            }
            Some(Command::SetPassword(password, reply)) => {
                let _ = reply.send(store.set_console_password(password.as_ref()).await);
            }
            Some(Command::ProviderCatalog(reply)) => {
                let _ = reply.send(store.provider_catalog().await);
            }
            Some(Command::SetProviderCatalog(catalog, reply)) => {
                let _ = reply.send(store.set_provider_catalog(&catalog).await);
            }
            Some(Command::Close) => commands.close(),
            None => return store.close().await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn entry(duration_ms: i64) -> LogEntry {
        LogEntry {
            kind: LogKind::Llm,
            timestamp_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_millis() as i64,
            duration_ms,
            status: 200,
            outcome: "complete".into(),
            model: None,
            protocol: None,
            usage_state: None,
            input_tokens: None,
            output_tokens: None,
            total_tokens: None,
            service: None,
            method: None,
            tool: None,
        }
    }

    #[tokio::test]
    async fn failed_record_surfaces_on_reads_and_shutdown_and_allows_settings_and_saves() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("gateway.db");
        let mut store = Store::open(&path, || "key".into()).await.unwrap();
        let mut config = store.load().await.unwrap();
        let db = Database::start(store).unwrap();
        db.record(entry(-1));
        db.record(entry(2));
        assert!(matches!(db.logs(None, None, 1).await, Err(Error::Storage)));
        assert!(matches!(db.log_summary(None).await, Err(Error::Storage)));
        let policy = Settings {
            log_retention_days: 30,
        };
        assert_eq!(db.set_settings(policy).await.unwrap(), policy);
        assert_eq!(db.settings().await.unwrap(), policy);
        config.keys.insert("second".into(), "second-secret".into());
        db.save(&config).await.unwrap();
        assert!(matches!(db.close().await, Err(Error::Storage)));
        assert!(matches!(db.close().await, Err(Error::Storage)));
        let mut store = Store::open(&path, || unreachable!()).await.unwrap();
        assert_eq!(store.load().await.unwrap().keys, config.keys);
        assert_eq!(store.log_summary(None).await.unwrap().requests, 1);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn burst_records_progress_with_the_gateway_executor_blocked_and_shutdown_drains() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("gateway.db");
        let store = Store::open(&path, || "key".into()).await.unwrap();
        let db = Database::start(store).unwrap();
        for duration in 0..600 {
            db.record(entry(duration));
        }
        let rows = db.logs(None, None, 2).await.unwrap();
        assert_eq!(rows[0].entry.duration_ms, 599);
        assert_eq!(rows[1].entry.duration_ms, 598);
        assert_eq!(db.log_summary(None).await.unwrap().requests, 600);
        for duration in 600..900 {
            db.record(entry(duration));
        }
        let (first, second) = tokio::join!(db.close(), db.close());
        first.unwrap();
        second.unwrap();
        let mut store = Store::open(&path, || unreachable!()).await.unwrap();
        assert_eq!(store.log_summary(None).await.unwrap().requests, 900);
    }
}
