use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::State,
    http::{HeaderMap, Request, Uri},
    routing::post,
};
use nyro_config::gateway::Config;
use nyro_limit::ConcurrencyLimit;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

async fn upstream(
    State(calls): State<mpsc::UnboundedSender<(Uri, HeaderMap, Value)>>,
    uri: Uri,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Json<Value> {
    let model = &body["model"];
    let answer = if uri.path().ends_with("/messages") {
        json!({"id":"msg_1","type":"message","role":"assistant","model":model,"content":[{"type":"text","text":"Hello"}],
            "stop_reason":"end_turn","usage":{"input_tokens":1,"output_tokens":1}})
    } else if uri.path().ends_with("/responses") {
        json!({"id":"resp_1","object":"response","created_at":1,"model":model,"status":"completed",
            "output":[{"type":"message","id":"msg_1","role":"assistant","status":"completed","content":[{"type":"output_text","text":"Hello","annotations":[]}]}]})
    } else if uri.path().ends_with("/embeddings") {
        json!({"object":"list","model":model,"data":[{"object":"embedding","index":0,"embedding":[0.25]}],
            "usage":{"prompt_tokens":1,"total_tokens":1}})
    } else {
        json!({"id":"chat_1","object":"chat.completion","created":1,"model":model,
            "choices":[{"index":0,"message":{"role":"assistant","content":"Hello"},"finish_reason":"stop"}]})
    };
    calls.send((uri, headers, body)).unwrap();
    Json(answer)
}

#[tokio::test]
async fn yaml_models_select_the_native_wire_api_and_keep_credentials_separate() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let (calls, mut captured) = mpsc::unbounded_channel();
    let mock = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new().fallback(post(upstream)).with_state(calls),
        )
        .await
        .unwrap()
    });
    let yaml = format!(
        "providers:
  - id: deepseek
    api_key: env.DEEPSEEK_API_KEY
models:
  - id: deepseek/arbitrary-future-name
  - id: local
    api_base: {origin}/custom/prefix/messages?api-version=2
    api_key: custom-secret
  - id: openlynx/vector
    api_base: {origin}/v1/embeddings
    api_key: vector-secret
keys:
  - id: client
    key: client-secret"
    );
    let mut compiled = Config::from_yaml_with(&yaml, |name| {
        (name == "DEEPSEEK_API_KEY").then(|| "vendor-secret".into())
    })
    .unwrap()
    .compile(|| panic!("explicit keys must not access the default file"))
    .unwrap();
    // Redirect only the real catalog origin to loopback. Keep its protocols and paths intact.
    let builtin = &compiled.llm.models["arbitrary-future-name"].backends[0].provider;
    let provider = compiled.llm.providers.get_mut(builtin).unwrap();
    assert_eq!(provider.base_url, "https://api.deepseek.com");
    provider.base_url = origin;
    let runtime = nyro_llm::Runtime::with_policies(
        compiled.llm,
        Arc::new(compiled.keys),
        ConcurrencyLimit::new(4).unwrap(),
        compiled.options,
        Default::default(),
        compiled.llm_policies,
    )
    .unwrap();
    for (public, inbound, outbound, credential) in [
        (
            "arbitrary-future-name",
            "/v1/chat/completions",
            "/chat/completions",
            "vendor-secret",
        ),
        (
            "arbitrary-future-name",
            "/v1/responses",
            "/responses",
            "vendor-secret",
        ),
        (
            "arbitrary-future-name",
            "/v1/messages",
            "/anthropic/v1/messages",
            "vendor-secret",
        ),
        (
            "arbitrary-future-name",
            "/v1beta/models/arbitrary-future-name:generateContent",
            "/chat/completions",
            "vendor-secret",
        ),
        (
            "vector",
            "/v1/embeddings",
            "/v1/embeddings",
            "vector-secret",
        ),
        (
            "local",
            "/v1/messages",
            "/custom/prefix/messages?api-version=2",
            "custom-secret",
        ),
        (
            "local",
            "/v1/chat/completions",
            "/custom/prefix/messages?api-version=2",
            "custom-secret",
        ),
    ] {
        let payload = match inbound {
            "/v1/responses" => json!({"model":public,"input":"hello"}),
            "/v1/embeddings" => json!({"model":public,"input":"hello"}),
            path if path.ends_with(":generateContent") => {
                json!({"contents":[{"role":"user","parts":[{"text":"hello"}]}]})
            }
            _ => {
                json!({"model":public,"max_tokens":20,"messages":[{"role":"user","content":"hello"}]})
            }
        };
        let builder = Request::post(inbound);
        let request = if inbound == "/v1/messages" {
            builder.header("x-api-key", "client-secret")
        } else {
            builder.header("authorization", "Bearer client-secret")
        }
        .body(Body::from(payload.to_string()))
        .unwrap();
        let response = runtime.handle(request, CancellationToken::new()).await;
        let status = response.status();
        let answer: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 16384).await.unwrap()).unwrap();
        assert_eq!(status, 200, "{inbound}: {answer}");
        let model_field = if inbound.ends_with(":generateContent") {
            "modelVersion"
        } else {
            "model"
        };
        assert_eq!(answer[model_field], public);
        let (uri, headers, body) = captured.try_recv().unwrap();
        assert_eq!(uri.path_and_query().unwrap().as_str(), outbound);
        assert_eq!(body["model"], public);
        if uri.path().ends_with("/messages") {
            assert_eq!(headers["x-api-key"], credential);
            assert!(!headers.contains_key("authorization"));
        } else {
            assert_eq!(
                headers["authorization"].to_str().unwrap(),
                format!("Bearer {credential}")
            );
            assert!(!headers.contains_key("x-api-key"));
        }
    }
    mock.abort();
}
