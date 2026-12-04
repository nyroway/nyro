use axum::{
    Router,
    extract::Path,
    http::{StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "webui-new/dist/assets/"]
struct Assets;

pub(super) fn routes() -> Router {
    Router::new()
        .route("/", get(index))
        .route("/logs", get(index))
        .route("/models", get(index))
        .route("/models/providers", get(index))
        .route("/keys", get(index))
        .route("/mcps", get(index))
        .route("/settings", get(index))
        .route("/assets/*name", get(asset))
}

async fn index() -> Html<&'static str> {
    Html(include_str!("../../webui-new/dist/index.html"))
}

async fn asset(Path(name): Path<String>) -> Response {
    let Some(file) = Assets::get(&name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    (
        [(header::CONTENT_TYPE, file.metadata.mimetype())],
        file.data,
    )
        .into_response()
}
