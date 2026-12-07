//! Bounded upstream byte streams and request-owned response cleanup.
use crate::observation::{Delivery, Observation};
use axum::{
    body::{Body, Bytes},
    http::Response,
};
use futures::{StreamExt, stream::BoxStream};
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

// Count raw bytes before the JSON collector or SSE parser can allocate for them.
// Count comments as well as data, and tolerate LF, CRLF and CR SSE line endings.
pub(crate) fn bounded(
    response: reqwest::Response,
    remaining: Arc<AtomicUsize>,
    frame_limit: Option<usize>,
) -> BoxStream<'static, Result<Bytes, io::Error>> {
    let mut frame = 0usize;
    let mut line = 0usize;
    let mut cr = false;
    response
        .bytes_stream()
        .map(move |chunk| {
            let chunk = chunk.map_err(|_| io::Error::other("MCP upstream read failed"))?;
            remaining
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                    n.checked_sub(chunk.len())
                })
                .map_err(|_| io::Error::other("MCP response limit exceeded"))?;
            if let Some(limit) = frame_limit {
                for &byte in &chunk {
                    if cr {
                        cr = false;
                        if byte == b'\n' {
                            continue;
                        }
                    }
                    frame = frame.saturating_add(1);
                    if frame > limit {
                        return Err(io::Error::other("MCP frame limit exceeded"));
                    }
                    if byte == b'\r' || byte == b'\n' {
                        cr = byte == b'\r';
                        if line == 0 {
                            frame = 0;
                        }
                        line = 0;
                    } else {
                        line += 1;
                    }
                }
            }
            Ok(chunk)
        })
        .boxed()
}

use futures::task::AtomicWaker;
use http_body::{Body as HttpBody, Frame};
use openlynx_limit::Permit;
use std::{
    pin::Pin,
    sync::Mutex,
    task::{Context, Poll},
};
use tokio::{task::JoinHandle, time::Instant};
use tokio_util::sync::CancellationToken;

struct State {
    body: Option<Body>,
    permit: Option<Permit>,
    observation: Option<Observation>,
    failed: bool,
}
impl State {
    fn take(&mut self) -> Option<Observation> {
        self.body.take();
        self.permit.take();
        self.observation.take()
    }
}
struct Retained {
    state: Arc<Mutex<State>>,
    cancel: CancellationToken,
    deadline: Instant,
    waker: Arc<AtomicWaker>,
    watchdog: JoinHandle<()>,
}
impl Retained {
    fn interrupted(&self) -> Option<Delivery> {
        if self.cancel.is_cancelled() {
            Some(Delivery::Cancelled)
        } else if Instant::now() >= self.deadline {
            Some(Delivery::Timeout)
        } else {
            None
        }
    }
    fn finish(&self, observation: Option<Observation>, delivery: Delivery) {
        self.watchdog.abort();
        self.cancel.cancel();
        if let Some(observation) = observation {
            observation.finish(delivery);
        }
    }
}
impl Drop for Retained {
    fn drop(&mut self) {
        let observation = self.state.lock().unwrap().take();
        self.finish(
            observation,
            self.interrupted().unwrap_or(Delivery::Cancelled),
        );
    }
}
fn interrupted_frame() -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
    Poll::Ready(Some(Err(axum::Error::new(io::Error::other(
        "MCP response cancelled or deadline exceeded",
    )))))
}
impl HttpBody for Retained {
    type Data = Bytes;
    type Error = axum::Error;
    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        self.waker.register(cx.waker());
        let mut state = self.state.lock().unwrap();
        if state.failed {
            state.failed = false;
            return interrupted_frame();
        }
        let Some(body) = state.body.as_mut() else {
            return Poll::Ready(None);
        };
        let (poll, delivery) = if let Some(delivery) = self.interrupted() {
            (interrupted_frame(), delivery)
        } else {
            let poll = Pin::new(&mut *body).poll_frame(cx);
            let delivery = match &poll {
                Poll::Ready(None) => Delivery::Complete,
                Poll::Ready(Some(Ok(_))) if body.is_end_stream() => Delivery::Complete,
                Poll::Ready(Some(Err(_))) => Delivery::Error,
                _ => return poll,
            };
            (poll, delivery)
        };
        let observation = state.take();
        drop(state);
        self.finish(observation, delivery);
        poll
    }
    fn is_end_stream(&self) -> bool {
        let state = self.state.lock().unwrap();
        state.body.is_none() && !state.failed
    }
}
pub(crate) fn retain(
    response: Response<Body>,
    permit: Option<Permit>,
    cancel: CancellationToken,
    deadline: Instant,
    mut observation: Option<Observation>,
) -> Response<Body> {
    let (parts, body) = response.into_parts();
    if let Some(record) = &mut observation {
        record.status = parts.status.as_u16();
    }
    if body.is_end_stream() {
        cancel.cancel();
        if let Some(observation) = observation {
            observation.finish(Delivery::Complete);
        }
        return Response::from_parts(parts, body);
    }
    let state = Arc::new(Mutex::new(State {
        body: Some(body),
        permit,
        observation,
        failed: false,
    }));
    let waker = Arc::new(AtomicWaker::new());
    let task_state = state.clone();
    let task_waker = waker.clone();
    let task_cancel = cancel.clone();
    let watchdog = tokio::spawn(async move {
        let delivery = tokio::select! {
            biased;
            _ = task_cancel.cancelled() => Delivery::Cancelled,
            _ = tokio::time::sleep_until(deadline) => Delivery::Timeout,
        };
        let observation = {
            let mut state = task_state.lock().unwrap();
            if state.body.is_none() {
                return;
            }
            state.failed = true;
            state.take()
        };
        task_cancel.cancel();
        if let Some(observation) = observation {
            observation.finish(delivery);
        }
        task_waker.wake();
    });
    Response::from_parts(
        parts,
        Body::new(Retained {
            state,
            cancel,
            deadline,
            waker,
            watchdog,
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use std::time::Duration;
    use tokio::sync::mpsc;

    #[tokio::test]
    async fn response_stream_error_overrides_a_successful_handler_result() {
        let (send, mut logs) = mpsc::unbounded_channel();
        let observation = Observation::new(
            Arc::new(move |log| send.send(log).unwrap()),
            Instant::now(),
            None,
            None,
        );
        observation.rpc_outcome.set("complete").unwrap();
        let frames = futures::stream::iter([
            Ok(Bytes::from_static(b"partial")),
            Err(io::Error::other("broken stream")),
        ]);
        let response = retain(
            Response::new(Body::from_stream(frames)),
            None,
            CancellationToken::new(),
            Instant::now() + Duration::from_secs(1),
            Some(observation),
        );
        assert!(to_bytes(response.into_body(), 1024).await.is_err());
        let log = logs.try_recv().unwrap();
        assert_eq!((log.status, log.outcome), (200, "error"));
        assert!(logs.recv().await.is_none());
    }
}
