//! Translate finalized workload observations into personal request history.
use super::database::Database;
use axum::extract::Request;
use openlynx_control::personal::activity::{LogEntry, LogKind};
use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone)]
pub(crate) struct Recorder(pub(super) Arc<Database>);

impl Recorder {
    pub(crate) fn attach(self, request: &mut Request) {
        let db = self.0;
        if crate::gateway::is_mcp_path(request.uri().path()) {
            let callback: openlynx_mcp::observation::RequestObserver =
                Arc::new(move |log| db.record(mcp_entry(log)));
            request.extensions_mut().insert(callback);
        } else {
            let callback: openlynx_llm::observation::RequestObserver =
                Arc::new(move |log| db.record(llm_entry(log)));
            request.extensions_mut().insert(callback);
        }
    }

    pub(crate) fn unavailable(&self, path: &str) {
        let record = if crate::gateway::is_mcp_path(path) {
            entry(LogKind::Mcp, 0, 503, "error")
        } else {
            let mut record = entry(LogKind::Llm, 0, 503, "error");
            record.usage_state = Some("not_attempted".into());
            record
        };
        self.0.record(record);
    }
}

fn entry(kind: LogKind, duration_ms: u64, status: u16, outcome: &str) -> LogEntry {
    let since_epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    LogEntry {
        kind,
        timestamp_ms: since_epoch.as_millis().try_into().unwrap_or(i64::MAX),
        status,
        outcome: outcome.to_owned(),
        duration_ms: duration_ms.try_into().unwrap_or(i64::MAX),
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

fn llm_entry(log: openlynx_llm::observation::RequestLog) -> LogEntry {
    let mut row = entry(LogKind::Llm, log.duration_ms, log.status, log.outcome);
    row.model = log.model;
    row.protocol = Some(log.protocol.to_owned());
    let tokens = [log.input_tokens, log.output_tokens, log.total_tokens]
        .map(|value| value.map(i64::try_from).transpose());
    row.usage_state = Some(
        match tokens {
            [Ok(input), Ok(output), Ok(total)] => {
                row.input_tokens = input;
                row.output_tokens = output;
                row.total_tokens = total;
                log.usage_state
            }
            _ => "invalid",
        }
        .to_owned(),
    );
    row
}

fn mcp_entry(log: openlynx_mcp::observation::RequestLog) -> LogEntry {
    LogEntry {
        service: log.service,
        method: log.method,
        tool: log.tool,
        ..entry(LogKind::Mcp, log.duration_ms, log.status, log.outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use openlynx_control::personal::Store;

    #[tokio::test]
    async fn open_requests_do_not_hold_log_capacity_or_delay_new_requests() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("history.db"), || "first-key".into())
            .await
            .unwrap();
        let db = Database::start(store).unwrap();
        let recorder = Recorder(db.clone());
        let mut in_flight = Vec::new();
        for _ in 0..300 {
            let mut request = Request::new(Body::empty());
            recorder.clone().attach(&mut request);
            in_flight.push(request);
        }
        recorder.unavailable("/mcp/offline");
        let recent = db.logs(None, None, 1).await.unwrap();
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].entry.kind, LogKind::Mcp);
        assert_eq!(recent[0].entry.status, 503);
        drop(in_flight);
        db.close().await.unwrap();
    }
}
