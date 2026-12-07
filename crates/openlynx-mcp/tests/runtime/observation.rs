use super::{config, request, response, runtime, upstream};
use axum::{
    body::{Body, Bytes, to_bytes},
    http::{Request, StatusCode},
};
use futures::{StreamExt, stream};
use openlynx_mcp::observation::{RequestLog, RequestObserver};
use std::{io, sync::Arc, time::Duration};
use tokio::sync::mpsc::{self, UnboundedReceiver};
use tokio_util::sync::CancellationToken;

fn observed(mut request: Request<Body>) -> (Request<Body>, UnboundedReceiver<RequestLog>) {
    let (sender, receiver) = mpsc::unbounded_channel();
    let observer: RequestObserver = Arc::new(move |log| sender.send(log).unwrap());
    request.extensions_mut().insert(observer);
    (request, receiver)
}

fn only_log(mut receiver: UnboundedReceiver<RequestLog>) -> RequestLog {
    let log = receiver.try_recv().expect("request finalized");
    assert!(matches!(
        receiver.try_recv(),
        Err(mpsc::error::TryRecvError::Disconnected)
    ));
    log
}

#[tokio::test]
async fn records_the_rpc_outcome_after_the_last_frame() {
    for (mode, method, tool, outcome) in [
        ("json", "server/discover", None, "complete"),
        ("json", "tools/list", None, "complete"),
        (
            "success",
            "tools/call",
            Some("search_documents"),
            "complete",
        ),
        ("sse", "tools/call", Some("search_documents"), "tool_error"),
        (
            "internal-error",
            "tools/call",
            Some("search_documents"),
            "error",
        ),
    ] {
        let upstream = upstream(mode).await;
        let runtime = runtime(config(&upstream.url));
        let (req, mut logs) = observed(request(method, tool, "client-secret"));
        let response = runtime.handle(req, CancellationToken::new()).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert!(logs.try_recv().is_err(), "body is still unread");
        let mut frames = response.into_body().into_data_stream();
        let frame = frames.next().await.unwrap().unwrap();
        let body: serde_json::Value = serde_json::from_slice(&frame).unwrap();
        assert_eq!(body.get("error").is_some(), mode == "internal-error");
        let log = only_log(logs);
        drop(frames);
        assert_eq!(log.service.as_deref(), Some("knowledge"));
        assert_eq!(log.method.as_deref(), Some(method));
        assert_eq!(log.tool.as_deref(), tool);
        assert_eq!(log.status, 200);
        assert_eq!(log.outcome, outcome);
    }
}

#[tokio::test]
async fn rejects_untrusted_labels_and_records_http_failures() {
    let runtime = runtime(config("http://127.0.0.1:1/mcp"));
    let mut unknown = request("private-method", None, "wrong");
    *unknown.uri_mut() = "/mcp/private-id?secret=private-query".parse().unwrap();
    for (req, status, service, method) in [
        (unknown, StatusCode::NOT_FOUND, None, None),
        (
            request("tools/call", Some("private-tool"), "wrong"),
            StatusCode::UNAUTHORIZED,
            Some("knowledge"),
            Some("tools/call"),
        ),
        (
            request("tools/call", Some("private-tool"), "client-secret"),
            StatusCode::FORBIDDEN,
            Some("knowledge"),
            Some("tools/call"),
        ),
    ] {
        let (req, logs) = observed(req);
        assert_eq!(response(&runtime, req).await.0, status);
        let log = only_log(logs);
        assert_eq!(log.outcome, "error");
        assert_eq!(log.status, status.as_u16());
        assert_eq!(log.service.as_deref(), service);
        assert_eq!(log.method.as_deref(), method);
        assert_eq!(log.tool, None);
    }
}

#[tokio::test]
async fn head_response_finishes_at_headers_even_when_the_body_is_dropped_unpolled() {
    let runtime = runtime(config("http://127.0.0.1:1/mcp"));
    for (status, outcome) in [
        (StatusCode::METHOD_NOT_ALLOWED, "error"),
        (StatusCode::SERVICE_UNAVAILABLE, "cancelled"),
    ] {
        let (mut req, logs) = observed(request("tools/list", None, "client-secret"));
        *req.method_mut() = axum::http::Method::HEAD;
        let cancel = CancellationToken::new();
        if outcome == "cancelled" {
            cancel.cancel();
        }
        let response = runtime.handle(req, cancel).await;
        assert_eq!(response.status(), status);
        let empty = http_body::Body::is_end_stream(response.body());
        drop(response);
        let log = only_log(logs);
        assert_eq!((log.status, log.outcome), (status.as_u16(), outcome));
        assert!(empty, "HEAD must carry no response body");
    }
}

#[tokio::test]
async fn dropping_the_dispatch_future_reports_no_http_status() {
    let runtime = runtime(config("http://127.0.0.1:1/mcp"));
    let (parts, _) = request("tools/list", None, "client-secret").into_parts();
    let (req, logs) = observed(Request::from_parts(
        parts,
        Body::from_stream(stream::pending::<Result<Bytes, io::Error>>()),
    ));
    let mut dispatch = Box::pin(runtime.handle(req, CancellationToken::new()));
    assert!(futures::poll!(&mut dispatch).is_pending());
    drop(dispatch);
    let log = only_log(logs);
    assert_eq!((log.status, log.outcome), (0, "cancelled"));
}

#[tokio::test]
async fn interrupts_before_dispatch_return_a_readable_error() {
    let mut config = config("http://127.0.0.1:1/mcp");
    config.request_timeout_ms = 50;
    let runtime = runtime(config);
    for (status, cause) in [
        (StatusCode::SERVICE_UNAVAILABLE, "cancelled"),
        (StatusCode::GATEWAY_TIMEOUT, "timeout"),
    ] {
        let cancel = CancellationToken::new();
        if cause == "cancelled" {
            cancel.cancel();
        }
        let (parts, _) = request("tools/list", None, "client-secret").into_parts();
        let (req, logs) = observed(Request::from_parts(
            parts,
            Body::from_stream(stream::pending::<Result<Bytes, io::Error>>()),
        ));
        let response = runtime.handle(req, cancel).await;
        assert_eq!(response.status(), status);
        let error = to_bytes(response.into_body(), 1024).await.unwrap();
        assert!(serde_json::from_slice::<serde_json::Value>(&error).unwrap()["error"].is_object());
        let log = only_log(logs);
        assert_eq!((log.status, log.outcome), (status.as_u16(), cause));
    }
}

#[tokio::test]
async fn drop_cancellation_and_idle_timeout_finalize_once() {
    let mut config = config("http://127.0.0.1:1/mcp");
    config.request_timeout_ms = 50;
    let runtime = runtime(config);
    for cause in ["drop", "cancelled", "timeout"] {
        let cancel = CancellationToken::new();
        let (req, mut logs) = observed(request("server/discover", None, "client-secret"));
        let response = runtime.handle(req, cancel.clone()).await;
        assert_eq!(response.status(), StatusCode::OK);
        if cause == "drop" {
            drop(response);
            let log = only_log(logs);
            assert_eq!((log.status, log.outcome), (200, "cancelled"));
        } else {
            if cause == "cancelled" {
                cancel.cancel();
            }
            let log = tokio::time::timeout(Duration::from_secs(2), logs.recv())
                .await
                .expect("idle response must finalize")
                .unwrap();
            assert_eq!((log.status, log.outcome), (200, cause));
            assert!(to_bytes(response.into_body(), 1024).await.is_err());
            assert!(logs.recv().await.is_none());
            if cause == "timeout" {
                assert!(log.duration_ms >= 50);
            }
        }
    }
}

#[tokio::test]
async fn progress_stream_reports_the_terminal_tool_result_once_at_eof() {
    let upstream = upstream("progress").await;
    let runtime = runtime(config(&upstream.url));
    let (parts, body) =
        request("tools/call", Some("search_documents"), "client-secret").into_parts();
    let mut rpc: serde_json::Value =
        serde_json::from_slice(&to_bytes(body, 4096).await.unwrap()).unwrap();
    rpc["params"]["_meta"]["progressToken"] = "client-progress".into();
    let (req, mut logs) = observed(Request::from_parts(parts, Body::from(rpc.to_string())));
    let response = runtime.handle(req, CancellationToken::new()).await;
    assert_eq!(response.headers()["content-type"], "text/event-stream");
    let mut frames = response.into_body().into_data_stream();
    let progress = frames.next().await.unwrap().unwrap();
    assert!(
        std::str::from_utf8(&progress)
            .unwrap()
            .contains("notifications/progress")
    );
    assert!(logs.try_recv().is_err());
    let result = frames.next().await.unwrap().unwrap();
    assert!(
        std::str::from_utf8(&result)
            .unwrap()
            .contains("tool-result")
    );
    assert!(frames.next().await.is_none());
    let log = only_log(logs);
    assert_eq!((log.status, log.outcome), (200, "tool_error"));
}
