use super::{Console, catalog, session};
use axum::{
    Json, Router,
    extract::{
        ConnectInfo, DefaultBodyLimit, Path, Query, Request, State,
        rejection::{JsonRejection, QueryRejection},
    },
    http::{HeaderMap, StatusCode, Uri, header, uri::Authority},
    middleware::{self, Next},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post, put},
};
use openlynx_config::gateway::MAX_CONFIG_BYTES;
use openlynx_control::{
    Error,
    personal::{
        activity::{Log, LogKind, LogSummary, Settings},
        resources::{self, Kind},
    },
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
};

pub(super) struct ApiError(pub(super) Error);
impl From<Error> for ApiError {
    fn from(error: Error) -> Self {
        Self(error)
    }
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let message = self.0.to_string();
        let (status, code) = match self.0 {
            Error::NotFound => (StatusCode::NOT_FOUND, "not_found"),
            Error::AlreadyExists => (StatusCode::CONFLICT, "already_exists"),
            Error::Referenced => (StatusCode::CONFLICT, "resource_required"),
            Error::Invalid | Error::InvalidResource(_) => {
                (StatusCode::BAD_REQUEST, "invalid_resource")
            }
            Error::OutcomeUnknown => (StatusCode::SERVICE_UNAVAILABLE, "storage_outcome_unknown"),
            Error::Schema | Error::Storage | Error::Busy => {
                (StatusCode::SERVICE_UNAVAILABLE, "storage_unavailable")
            }
        };
        (
            status,
            Json(json!({"error": {"code": code, "message": message}})),
        )
            .into_response()
    }
}

async fn list(
    State(console): State<Arc<Console>>,
    Path(kind): Path<String>,
) -> Result<Json<Vec<Value>>, ApiError> {
    let kind = Kind::parse(&kind)?;
    Ok(Json(resources::list(
        &console.state.lock().await.config,
        kind,
    )))
}
async fn item(
    State(console): State<Arc<Console>>,
    Path((kind, id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let kind = Kind::parse(&kind)?;
    Ok(Json(resources::get(
        &console.state.lock().await.config,
        kind,
        &id,
    )?))
}

async fn create(
    State(console): State<Arc<Console>>,
    Path(kind): Path<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Response {
    write(console, kind, None, body, StatusCode::CREATED).await
}
async fn replace(
    State(console): State<Arc<Console>>,
    Path((kind, id)): Path<(String, String)>,
    body: Result<Json<Value>, JsonRejection>,
) -> Response {
    write(console, kind, Some(id), body, StatusCode::OK).await
}
async fn write(
    console: Arc<Console>,
    kind: String,
    id: Option<String>,
    body: Result<Json<Value>, JsonRejection>,
    status: StatusCode,
) -> Response {
    let kind = match Kind::parse(&kind) {
        Ok(kind) => kind,
        Err(error) => return ApiError(error).into_response(),
    };
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return invalid_json(error),
    };
    match console.mutate(kind, id, Some(body)).await {
        Ok(value) => (status, Json(value)).into_response(),
        Err(error) => ApiError(error).into_response(),
    }
}
async fn remove(
    State(console): State<Arc<Console>>,
    Path((kind, id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    console.mutate(Kind::parse(&kind)?, Some(id), None).await?;
    Ok(StatusCode::NO_CONTENT)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyId {
    id: String,
}

async fn key_secret(
    State(console): State<Arc<Console>>,
    body: Result<Json<KeyId>, JsonRejection>,
) -> Response {
    let id = match body {
        Ok(Json(key)) => key.id,
        Err(error) => return invalid_json(error),
    };
    let state = console.state.lock().await;
    if !state.writable {
        return ApiError(Error::Storage).into_response();
    }
    match state.config.keys.get(&id) {
        Some(key) => Json(json!({ "id": id, "key": key })).into_response(),
        None => ApiError(Error::NotFound).into_response(),
    }
}

pub(super) fn invalid_json(error: JsonRejection) -> Response {
    (error.status(), Json(json!({"error":{"code":"invalid_json", "message":"Expected a valid JSON object within the request size limit."}}))).into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LogQuery {
    kind: Option<LogKind>,
    before: Option<i64>,
    limit: Option<u32>,
}

async fn request_logs(
    State(console): State<Arc<Console>>,
    query: Result<Query<LogQuery>, QueryRejection>,
) -> Result<Json<Vec<Log>>, ApiError> {
    let Query(query) = query.map_err(|_| {
        Error::InvalidResource(
            "Use kind=llm or kind=mcp, a positive before cursor, and a limit from 1 to 200.",
        )
    })?;
    Ok(Json(
        console
            .database
            .logs(query.kind, query.before, query.limit.unwrap_or(50))
            .await?,
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SummaryQuery {
    kind: Option<LogKind>,
}

async fn log_summary(
    State(console): State<Arc<Console>>,
    query: Result<Query<SummaryQuery>, QueryRejection>,
) -> Result<Json<LogSummary>, ApiError> {
    let Query(query) = query.map_err(|_| {
        Error::InvalidResource("Use kind=llm or kind=mcp to filter the log summary.")
    })?;
    Ok(Json(console.database.log_summary(query.kind).await?))
}

async fn settings(State(console): State<Arc<Console>>) -> Result<Json<Settings>, ApiError> {
    Ok(Json(console.database.settings().await?))
}

async fn save_settings(
    State(console): State<Arc<Console>>,
    body: Result<Json<Settings>, JsonRejection>,
) -> Response {
    let settings = match body {
        Ok(Json(settings)) => settings,
        Err(JsonRejection::JsonDataError(_)) => {
            return ApiError(Error::InvalidResource(
                "Expected log_retention_days as a positive integer.",
            ))
            .into_response();
        }
        Err(error) => return invalid_json(error),
    };
    match console.database.set_settings(settings).await {
        Ok(settings) => Json(settings).into_response(),
        Err(error) => ApiError(error).into_response(),
    }
}

pub(crate) fn mount(gateway: Router, console: Arc<Console>) -> Router {
    let recorder = super::Recorder(console.database.clone());
    let password_body = DefaultBodyLimit::max(16 * 1024);
    let api = Router::new()
        .route(
            "/version",
            get(|| async { Json(json!({ "version": env!("CARGO_PKG_VERSION") })) }),
        )
        .route("/logs", get(request_logs))
        .route("/logs/summary", get(log_summary))
        .route("/settings", get(settings).put(save_settings))
        .route("/provider-catalog", get(catalog::current))
        .route("/provider-catalog/refresh", post(catalog::refresh))
        .route("/key-secret", post(key_secret))
        .route(
            "/password",
            put(session::change_password).layer(password_body),
        )
        .route(
            "/password/clear",
            post(session::clear_password).layer(password_body),
        )
        .route("/:kind", get(list).post(create))
        .route("/:kind/*id", get(item).put(replace).delete(remove))
        .route_layer(middleware::from_fn_with_state(
            console.clone(),
            session::require_login,
        ))
        .route(
            "/session",
            get(session::status)
                .post(session::login)
                .delete(session::logout)
                .layer(password_body),
        )
        .fallback(|| async { StatusCode::NOT_FOUND })
        .layer(DefaultBodyLimit::max(MAX_CONFIG_BYTES))
        .with_state(console);
    let local = Router::new()
        .route("/", get(|| async { Redirect::temporary("/console/") }))
        .nest_service("/console", super::web::routes().nest("/api/v1", api))
        .route_layer(middleware::from_fn(local_only));
    gateway.layer(axum::Extension(recorder)).merge(local)
}

fn loopback(ip: IpAddr) -> bool {
    ip.is_loopback()
        || matches!(ip, IpAddr::V6(v6) if v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback()))
}

fn local_authority(authority: &Authority) -> bool {
    let host = authority.host();
    !authority.as_str().contains('@')
        && (host.eq_ignore_ascii_case("localhost")
            || host
                .trim_start_matches('[')
                .trim_end_matches(']')
                .parse()
                .is_ok_and(loopback))
}

fn local_request(request: &Request) -> bool {
    if !request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .is_some_and(|peer| loopback(peer.0.ip()))
    {
        return false;
    }
    let headers: &HeaderMap = request.headers();
    let mut hosts = headers.get_all(header::HOST).iter();
    let authority = match hosts.next() {
        Some(value) => value.to_str().ok().and_then(|s| s.parse().ok()),
        None => request.uri().authority().cloned(),
    };
    let Some(authority) = authority.filter(local_authority) else {
        return false;
    };
    if hosts.next().is_some()
        || headers
            .get("sec-fetch-site")
            .is_some_and(|s| s == "cross-site")
    {
        return false;
    }
    let mut origins = headers.get_all(header::ORIGIN).iter();
    let Some(origin) = origins.next() else {
        return true;
    };
    origins.next().is_none()
        && origin
            .to_str()
            .ok()
            .and_then(|s| s.parse::<Uri>().ok())
            .is_some_and(|uri| {
                uri.scheme_str() == Some("http")
                    && uri.authority().is_some_and(|a| a == &authority)
                    && uri.path() == "/"
                    && uri.query().is_none()
            })
}

async fn local_only(request: Request, next: Next) -> Response {
    let mut response = if local_request(&request) {
        next.run(request).await
    } else {
        (
            StatusCode::FORBIDDEN,
            Json(json!({"error":{"code":"local_console_only"}})),
        )
            .into_response()
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn console_checks_the_socket_peer_host_and_browser_origin() {
        fn accepts(peer: &str, host: &str, origin: Option<&str>) -> bool {
            let mut request = Request::builder()
                .header(header::HOST, host)
                .header("x-forwarded-for", "127.0.0.1")
                .extension(ConnectInfo(peer.parse::<SocketAddr>().unwrap()));
            if let Some(origin) = origin {
                request = request.header(header::ORIGIN, origin);
            }
            local_request(&request.body(axum::body::Body::empty()).unwrap())
        }
        assert!(accepts("127.0.0.1:1", "localhost:19530", None));
        assert!(accepts(
            "[::1]:1",
            "[::1]:19530",
            Some("http://[::1]:19530")
        ));
        assert!(!accepts("192.0.2.1:1", "localhost:19530", None));
        assert!(!accepts("127.0.0.1:1", "other.example:19530", None));
        assert!(!accepts(
            "127.0.0.1:1",
            "localhost:19530",
            Some("http://localhost:1234")
        ));
        assert!(!accepts("127.0.0.1:1", "localhost:19530", Some("null")));
    }
}
