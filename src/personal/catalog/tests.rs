use super::*;
use crate::bootstrap::Application;
use axum::{Router, body::to_bytes, routing::get};
use openlynx_control::personal::resources::Kind;
use openlynx_kernel::Host;
use serde_json::{Value, json};
use std::path::Path;
use tokio::{net::TcpListener, sync::Notify};

async fn open(path: &Path) -> Arc<Console> {
    Console::open(
        path,
        Arc::new(Application::new(1).unwrap()),
        Arc::new(Host::new(Default::default())),
        19530,
    )
    .await
    .unwrap()
}

async fn catalog(console: &Arc<Console>) -> Value {
    let response = current(State(console.clone())).await.into_response();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), MAX_CATALOG_BYTES)
        .await
        .unwrap();
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn download_limit_applies_across_chunks_without_a_content_length() {
    fn streamed() -> reqwest::Response {
        let chunks = [Ok::<_, std::io::Error>("abc"), Ok("def")];
        axum::http::Response::new(reqwest::Body::wrap_stream(futures::stream::iter(chunks))).into()
    }
    assert_eq!(read_body(streamed(), 6).await.unwrap(), b"abcdef");
    assert!(read_body(streamed(), 5).await.is_err());
}

#[tokio::test]
async fn refresh_persists_suggestions_without_changing_the_active_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("personal.db");
    let console = open(&path).await;
    let bundled = catalog(&console).await;
    console
        .clone()
        .mutate(
            Kind::Providers,
            None,
            Some(json!({"id":"openai","api_key":"fixture-key"})),
        )
        .await
        .unwrap();
    console
        .clone()
        .mutate(
            Kind::Models,
            None,
            Some(json!({"id":"openai/independent-model"})),
        )
        .await
        .unwrap();
    let generation = console.host.acquire().unwrap().generation().id;

    let entries = ["anthropic", "deepseek", "google", "openai", "openrouter"].map(|id| {
        (
            id.into(),
            json!({"id":id, "name":id, "models":{"team/new":{"id":"team/new"}}}),
        )
    });
    let mut payload = Value::Object(entries.into_iter().collect());
    payload["google"]["models"]["gemini-test"] = json!({"id":"gemini-test"});
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let fixture = Router::new()
        .route(
            "/api.json",
            get({
                let started = started.clone();
                let release = release.clone();
                move || async move {
                    started.notify_one();
                    release.notified().await;
                    Json(payload)
                }
            }),
        )
        .route("/partial", get(|| async { Json(json!({"google": {}})) }))
        .route(
            "/offline",
            get(|| async { StatusCode::SERVICE_UNAVAILABLE }),
        );
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
    let refresh = tokio::spawn({
        let console = console.clone();
        async move { refresh_from(&console, &format!("http://{addr}/api.json")).await }
    });
    tokio::time::timeout(Duration::from_secs(5), started.notified())
        .await
        .unwrap();
    assert_eq!(catalog(&console).await, bundled);
    let concurrent = tokio::time::timeout(
        Duration::from_secs(2),
        refresh_from(&console, &format!("http://{addr}/api.json")),
    )
    .await
    .expect("a concurrent refresh should return immediately");
    assert_eq!(concurrent.status(), StatusCode::CONFLICT);
    release.notify_one();
    let response = refresh.await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let updated = catalog(&console).await;
    let body = to_bytes(response.into_body(), MAX_CATALOG_BYTES)
        .await
        .unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), updated);
    for provider in updated.as_array().unwrap() {
        let expected = if provider["id"] == "google" {
            "gemini-test"
        } else {
            "team/new"
        };
        assert_eq!(provider["models"], json!([expected]));
    }
    assert!(
        updated
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == "openai" && p["name"] == "OpenAI")
    );
    for endpoint in ["partial", "offline"] {
        assert_eq!(
            refresh_from(&console, &format!("http://{addr}/{endpoint}"))
                .await
                .status(),
            StatusCode::BAD_GATEWAY
        );
        assert_eq!(catalog(&console).await, updated);
    }
    assert_eq!(console.host.acquire().unwrap().generation().id, generation);
    console.close().await.unwrap();
    server.abort();
    let _ = server.await;

    let reopened = open(&path).await;
    assert_eq!(catalog(&reopened).await, updated);
    assert!(
        reopened
            .state
            .lock()
            .await
            .config
            .models
            .iter()
            .any(|model| model.id == "openai/independent-model")
    );
    reopened
        .database
        .set_provider_catalog("{corrupt".into())
        .await
        .unwrap();
    reopened.close().await.unwrap();
    let recovered = open(&path).await;
    assert_eq!(catalog(&recovered).await, bundled);
    recovered.close().await.unwrap();
}
