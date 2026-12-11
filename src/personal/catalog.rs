//! The console refreshes model suggestions independently of active gateway configuration.
use super::{Console, http::ApiError};
use anyhow::{Context, ensure};
use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use openlynx_config::gateway::accepts_catalog_model;
use openlynx_control::personal::MAX_CATALOG_BYTES;
use openlynx_provider::catalog::{Catalog, MAX_CACHE_BYTES};
use serde_json::json;
use std::{sync::Arc, time::Duration};

const MODELS_DEV: &str = "https://models.dev/experimental/v2.0/api.json";
const MAX_DOWNLOAD_BYTES: usize = 32 * 1024 * 1024;

pub(super) async fn current(
    State(console): State<Arc<Console>>,
) -> Result<Json<Catalog>, ApiError> {
    let cached = console.database.provider_catalog().await?;
    if let Some(value) = cached {
        match Catalog::from_cache(&value)
            .and_then(|catalog| catalog.retain_supported(accepts_catalog_model))
        {
            Ok(catalog) => return Ok(Json(catalog)),
            Err(_) => {
                tracing::warn!("Invalid provider catalog cache, using bundled model suggestions")
            }
        }
    }
    Ok(Json(Catalog::bundled()))
}

pub(super) async fn refresh(State(console): State<Arc<Console>>) -> Response {
    refresh_from(&console, MODELS_DEV).await
}

async fn refresh_from(console: &Console, url: &str) -> Response {
    let Ok(_guard) = console.catalog_refresh.try_lock() else {
        let body = json!({"error": {
            "code": "catalog_refresh_in_progress",
            "message": "A catalog refresh is already running."
        }});
        return (StatusCode::CONFLICT, Json(body)).into_response();
    };
    let (catalog, cached) = match download(url).await {
        Ok(snapshot) => snapshot,
        Err(error) => {
            tracing::warn!(%error, "Provider catalog refresh failed");
            let body = json!({"error": {
                "code": "catalog_refresh_failed",
                "message": "Could not fetch a valid catalog from models.dev."
            }});
            return (StatusCode::BAD_GATEWAY, Json(body)).into_response();
        }
    };
    match console.database.set_provider_catalog(cached).await {
        Ok(()) => Json(catalog).into_response(),
        Err(error) => ApiError(error).into_response(),
    }
}

async fn download(url: &str) -> anyhow::Result<(Catalog, String)> {
    let response = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("OpenLynx/", env!("CARGO_PKG_VERSION")))
        .build()?
        .get(url)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .context("Could not reach the catalog server")?;
    ensure!(
        response.status() == StatusCode::OK,
        "Catalog server returned HTTP {}",
        response.status()
    );
    let body = read_body(response, MAX_DOWNLOAD_BYTES).await?;
    // Parsing the full public feed is CPU work and can take longer than a gateway request.
    tokio::task::spawn_blocking(move || {
        let catalog = Catalog::from_models_dev(&body)
            .and_then(|catalog| catalog.retain_supported(accepts_catalog_model))
            .context("Invalid models.dev catalog")?;
        let cached = serde_json::to_string(&catalog)?;
        ensure!(
            cached.len() <= MAX_CATALOG_BYTES.min(MAX_CACHE_BYTES),
            "Supported provider catalog exceeds the cache limit"
        );
        Ok((catalog, cached))
    })
    .await?
}

async fn read_body(mut response: reqwest::Response, limit: usize) -> anyhow::Result<Vec<u8>> {
    ensure!(
        response.content_length().is_none_or(|n| n <= limit as u64),
        "Catalog response exceeds the download limit"
    );
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .context("Incomplete catalog response")?
    {
        ensure!(
            chunk.len() <= limit - body.len(),
            "Catalog response exceeds the download limit"
        );
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[cfg(test)]
mod tests;
