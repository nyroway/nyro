use super::{
    Console,
    http::{ApiError, invalid_json},
};
use axum::{
    Json,
    extract::{Request, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use openlynx_authn::key_digest;
use openlynx_control::{Error, personal::password::ConsolePassword};
use rand::{
    distributions::{Alphanumeric, DistString},
    rngs::OsRng,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::VecDeque,
    sync::Arc,
    time::{Duration, Instant},
};

const SESSION_TTL: Duration = Duration::from_secs(12 * 60 * 60);
const MAX_SESSIONS: usize = 64;
const TOKEN_LENGTH: usize = 48;

pub(super) struct Sessions {
    password: PasswordState,
    cookie_name: String,
    tokens: VecDeque<([u8; 32], Instant)>,
}

enum PasswordState {
    Known(Option<ConsolePassword>),
    // SQLite must be reopened before serving further management requests.
    Unknown,
}

enum AccessError {
    LoginRequired,
    InvalidCurrentPassword,
    Control(Error),
}

impl IntoResponse for AccessError {
    fn into_response(self) -> Response {
        match self {
            Self::LoginRequired => error(StatusCode::UNAUTHORIZED, "login_required"),
            Self::InvalidCurrentPassword => {
                error(StatusCode::FORBIDDEN, "invalid_current_password")
            }
            Self::Control(reason) => ApiError(reason).into_response(),
        }
    }
}

#[derive(Serialize)]
struct Status {
    password_set: bool,
    authenticated: bool,
}

impl Sessions {
    pub(super) fn new(password: Option<ConsolePassword>, port: u16) -> Self {
        Self {
            password: PasswordState::Known(password),
            // Browsers share host cookies across ports. Allow separate local gateways.
            cookie_name: format!("openlynx_console_{port}"),
            tokens: VecDeque::new(),
        }
    }

    fn token(&self, headers: &HeaderMap) -> Option<[u8; 32]> {
        let mut cookies = headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|header| header.to_str().ok())
            .flat_map(|header| header.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .filter(|(name, _)| *name == self.cookie_name);
        let (_, value) = cookies.next()?;
        (cookies.next().is_none()
            && value.len() == TOKEN_LENGTH
            && value.bytes().all(|c| c.is_ascii_alphanumeric()))
        .then(|| key_digest(value))
    }

    fn password(&self) -> Result<Option<&ConsolePassword>, AccessError> {
        match &self.password {
            PasswordState::Known(password) => Ok(password.as_ref()),
            PasswordState::Unknown => Err(AccessError::Control(Error::OutcomeUnknown)),
        }
    }

    fn authenticated(&self, headers: &HeaderMap, now: Instant) -> bool {
        self.token(headers).is_some_and(|token| {
            self.tokens
                .iter()
                .any(|(digest, expiry)| *expiry > now && *digest == token)
        })
    }

    fn authorized(&self, headers: &HeaderMap) -> Result<Option<&ConsolePassword>, AccessError> {
        let password = self.password()?;
        if password.is_some() && !self.authenticated(headers, Instant::now()) {
            return Err(AccessError::LoginRequired);
        }
        Ok(password)
    }

    fn status(&self, headers: &HeaderMap) -> Result<Status, AccessError> {
        Ok(Status {
            password_set: self.password()?.is_some(),
            authenticated: self.authenticated(headers, Instant::now()),
        })
    }

    fn revoke(&mut self, headers: &HeaderMap) {
        if let Some(token) = self.token(headers) {
            self.tokens.retain(|(digest, _)| *digest != token);
        }
    }

    fn issue(&mut self, now: Instant) -> String {
        while self
            .tokens
            .front()
            .is_some_and(|(_, expiry)| *expiry <= now)
        {
            self.tokens.pop_front();
        }
        if self.tokens.len() == MAX_SESSIONS {
            self.tokens.pop_front();
        }
        let token = Alphanumeric.sample_string(&mut OsRng, TOKEN_LENGTH);
        self.tokens
            .push_back((key_digest(&token), now + SESSION_TTL));
        self.cookie(&token, SESSION_TTL.as_secs())
    }

    fn cookie(&self, token: &str, seconds: u64) -> String {
        format!(
            "{}={token}; Path=/console/api/v1; HttpOnly; SameSite=Strict; Max-Age={seconds}",
            self.cookie_name
        )
    }

    fn signed_out_response(&self) -> Response {
        (
            StatusCode::NO_CONTENT,
            [(header::SET_COOKIE, self.cookie("", 0))],
        )
            .into_response()
    }
}

fn error(status: StatusCode, code: &str) -> Response {
    (status, Json(json!({"error":{"code":code}}))).into_response()
}

pub(super) async fn require_login(
    State(console): State<Arc<Console>>,
    request: Request,
    next: Next,
) -> Response {
    {
        let sessions = console.sessions.lock().await;
        if let Err(reason) = sessions.authorized(request.headers()) {
            return reason.into_response();
        }
    }
    next.run(request).await
}

pub(super) async fn status(State(console): State<Arc<Console>>, headers: HeaderMap) -> Response {
    match console.sessions.lock().await.status(&headers) {
        Ok(status) => Json(status).into_response(),
        Err(reason) => reason.into_response(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Login {
    password: String,
}

pub(super) async fn login(
    State(console): State<Arc<Console>>,
    headers: HeaderMap,
    body: Result<Json<Login>, JsonRejection>,
) -> Response {
    let Json(login) = match body {
        Ok(login) => login,
        Err(reason) => return invalid_json(reason),
    };
    tokio::spawn(async move {
        let mut sessions = console.sessions.lock().await;
        let stored = match sessions.password() {
            Ok(Some(stored)) => stored.clone(),
            Ok(None) => {
                return Json(Status {
                    password_set: false,
                    authenticated: false,
                })
                .into_response();
            }
            Err(reason) => return reason.into_response(),
        };
        match tokio::task::spawn_blocking(move || stored.verifies(&login.password)).await {
            Ok(true) => {
                sessions.revoke(&headers);
                let cookie = sessions.issue(Instant::now());
                (
                    [(header::SET_COOKIE, cookie)],
                    Json(Status {
                        password_set: true,
                        authenticated: true,
                    }),
                )
                    .into_response()
            }
            Ok(false) => error(StatusCode::UNAUTHORIZED, "invalid_credentials"),
            Err(_) => ApiError(Error::Storage).into_response(),
        }
    })
    .await
    .unwrap_or_else(|_| ApiError(Error::Storage).into_response())
}

pub(super) async fn logout(State(console): State<Arc<Console>>, headers: HeaderMap) -> Response {
    let mut sessions = console.sessions.lock().await;
    sessions.revoke(&headers);
    sessions.signed_out_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PasswordChange {
    current_password: Option<String>,
    new_password: String,
}

pub(super) async fn change_password(
    State(console): State<Arc<Console>>,
    headers: HeaderMap,
    body: Result<Json<PasswordChange>, JsonRejection>,
) -> Response {
    let Json(change) = match body {
        Ok(change) => change,
        Err(reason) => return invalid_json(reason),
    };
    update_password(
        console,
        headers,
        change.current_password,
        Some(change.new_password),
    )
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PasswordClear {
    current_password: String,
}

pub(super) async fn clear_password(
    State(console): State<Arc<Console>>,
    headers: HeaderMap,
    body: Result<Json<PasswordClear>, JsonRejection>,
) -> Response {
    let Json(clear) = match body {
        Ok(clear) => clear,
        Err(reason) => return invalid_json(reason),
    };
    update_password(console, headers, Some(clear.current_password), None).await
}

async fn update_password(
    console: Arc<Console>,
    headers: HeaderMap,
    current_password: Option<String>,
    new_password: Option<String>,
) -> Response {
    // Persist and invalidate every session as one operation, even after a client disconnects.
    tokio::spawn(async move {
        let mut sessions = console.sessions.lock().await;
        let current = match sessions.authorized(&headers) {
            Ok(current) => current.cloned(),
            Err(reason) => return reason.into_response(),
        };
        if current.is_none() && new_password.is_none() {
            return sessions.signed_out_response();
        }
        let password = tokio::task::spawn_blocking(move || {
            if let Some(stored) = current
                && !current_password.is_some_and(|old| stored.verifies(&old))
            {
                return Err(AccessError::InvalidCurrentPassword);
            }
            new_password
                .as_deref()
                .map(ConsolePassword::hash)
                .transpose()
                .map_err(AccessError::Control)
        })
        .await;
        let password = match password {
            Ok(Ok(password)) => password,
            Ok(Err(reason)) => return reason.into_response(),
            Err(_) => return ApiError(Error::Storage).into_response(),
        };
        match console.database.set_password(password.clone()).await {
            Ok(()) => {
                sessions.password = PasswordState::Known(password);
                sessions.tokens.clear();
                sessions.signed_out_response()
            }
            Err(Error::OutcomeUnknown) => {
                sessions.password = PasswordState::Unknown;
                sessions.tokens.clear();
                ApiError(Error::OutcomeUnknown).into_response()
            }
            Err(reason) => ApiError(reason).into_response(),
        }
    })
    .await
    .unwrap_or_else(|_| ApiError(Error::Storage).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(cookie: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            cookie.split(';').next().unwrap().parse().unwrap(),
        );
        headers
    }

    #[test]
    fn expired_and_evicted_sessions_cannot_authenticate() {
        let mut sessions = Sessions::new(None, 19530);
        let now = Instant::now();
        let old = headers(&sessions.issue(now));
        let later = now + SESSION_TTL;
        assert!(!sessions.authenticated(&old, later));
        let first = headers(&sessions.issue(later));
        assert!(sessions.authenticated(&first, later));
        for _ in 0..MAX_SESSIONS {
            sessions.issue(later);
        }
        assert!(!sessions.authenticated(&first, later));
        assert_eq!(sessions.tokens.len(), MAX_SESSIONS);
    }

    #[test]
    fn an_uncertain_password_write_locks_both_open_and_authenticated_requests() {
        let mut sessions = Sessions::new(None, 19530);
        let cookie = headers(&sessions.issue(Instant::now()));
        sessions.password = PasswordState::Unknown;
        for headers in [HeaderMap::new(), cookie] {
            assert!(matches!(
                sessions.authorized(&headers),
                Err(AccessError::Control(Error::OutcomeUnknown))
            ));
            assert!(matches!(
                sessions.status(&headers),
                Err(AccessError::Control(Error::OutcomeUnknown))
            ));
        }
    }
}
