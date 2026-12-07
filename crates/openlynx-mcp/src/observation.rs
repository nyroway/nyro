//! Final request metadata delivered to an optional observer in the HTTP request extensions.
use std::sync::{Arc, OnceLock};
use tokio::time::Instant;

/// Insert this callback into the request extensions to receive the exchange's final record.
pub type RequestObserver = Arc<dyn Fn(RequestLog) + Send + Sync>;

#[derive(Debug)]
pub struct RequestLog {
    pub service: Option<String>,
    pub method: Option<String>,
    pub tool: Option<String>,
    /// HTTP response status, or zero if the request ended before a response was available.
    pub status: u16,
    /// One of `complete`, `error`, `tool_error`, `cancelled`, or `timeout`.
    pub outcome: &'static str,
    pub duration_ms: u64,
}

#[derive(Clone, Copy)]
pub(crate) enum Delivery {
    Complete,
    Error,
    Cancelled,
    Timeout,
}

pub(crate) struct Observation {
    observer: RequestObserver,
    started: Instant,
    service: Option<String>,
    pub method: Option<&'static str>,
    pub tool: Option<String>,
    pub status: u16,
    // A stateless SDK handler can finish after response headers when progress selects SSE.
    pub rpc_outcome: Arc<OnceLock<&'static str>>,
    delivery: Delivery,
}

impl Observation {
    pub fn new(
        observer: RequestObserver,
        started: Instant,
        service: Option<&str>,
        method: Option<&'static str>,
    ) -> Self {
        Self {
            observer,
            started,
            service: service.map(str::to_owned),
            method,
            tool: None,
            status: 0,
            rpc_outcome: Arc::default(),
            delivery: Delivery::Cancelled,
        }
    }

    pub fn finish(mut self, delivery: Delivery) {
        self.delivery = delivery;
    }
}

impl Drop for Observation {
    fn drop(&mut self) {
        let outcome = match self.delivery {
            Delivery::Complete if (200..300).contains(&self.status) => {
                self.rpc_outcome.get().copied().unwrap_or("error")
            }
            Delivery::Complete | Delivery::Error => "error",
            Delivery::Cancelled => "cancelled",
            Delivery::Timeout => "timeout",
        };
        (self.observer)(RequestLog {
            service: self.service.take(),
            method: self.method.map(str::to_owned),
            tool: self.tool.take(),
            status: self.status,
            outcome,
            duration_ms: self.started.elapsed().as_millis() as u64,
        });
    }
}
