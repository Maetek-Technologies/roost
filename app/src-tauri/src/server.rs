//! The local HTTP server the browser extension talks to.
//!
//! Listens on 127.0.0.1 only. Every request must carry the pairing token
//! (`Authorization: Bearer <token>`, shown in Settings), a loopback `Host`
//! (blocks DNS rebinding), and, if it has an `Origin`, an extension origin
//! (web pages can't use it even if they guessed the token).

use crate::pipeline::{self, Unattended};
use crate::AppState;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use roost_core::ingest::{Input, OnDuplicate};
use roost_core::settings;
use serde::Deserialize;
use serde_json::json;
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

pub const PORT: u16 = 47821;

/// Whether the server is up, for the settings screen.
#[derive(Default)]
pub struct ServerStatus(pub Mutex<Option<String>>);

impl ServerStatus {
    /// `None` = listening; `Some(reason)` = not running.
    pub fn error(&self) -> Option<String> {
        self.0.lock().ok().and_then(|e| e.clone())
    }
}

pub fn spawn(app: AppHandle) {
    app.manage(ServerStatus(Mutex::new(Some("starting…".into()))));
    tauri::async_runtime::spawn(async move {
        let result = run(app.clone()).await;
        let reason = match result {
            Ok(()) => "stopped".to_string(),
            Err(e) => format!("{e:#}"),
        };
        eprintln!("roost: extension server: {reason}");
        set_status(&app, Some(reason));
    });
}

fn set_status(app: &AppHandle, error: Option<String>) {
    if let Ok(mut s) = app.state::<ServerStatus>().0.lock() {
        *s = error;
    }
}

async fn run(app: AppHandle) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", PORT))
        .await
        .map_err(|e| anyhow::anyhow!("can't listen on 127.0.0.1:{PORT} ({e}) — is another roost running?"))?;
    set_status(&app, None);
    eprintln!("roost: extension server listening on 127.0.0.1:{PORT}");
    let router = Router::new()
        .route("/v1/status", get(status))
        .route("/v1/add", post(add))
        .route("/v1/bump", post(bump))
        // Page text from the browser can be large; the core caps what it keeps.
        .layer(DefaultBodyLimit::max(8 * 1024 * 1024))
        .with_state(app);
    axum::serve(listener, router).await?;
    Ok(())
}

type ApiResult = Result<Response, ApiError>;

struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

fn internal(e: impl std::fmt::Display) -> ApiError {
    ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

/// Host, Origin, then token. See the module docs.
fn authorize(app: &AppHandle, headers: &HeaderMap) -> Result<(), ApiError> {
    let get = |name| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or("");
    let host = get(header::HOST);
    if host != format!("127.0.0.1:{PORT}") && host != format!("localhost:{PORT}") {
        return Err(ApiError(StatusCode::FORBIDDEN, "bad host".into()));
    }
    let origin = get(header::ORIGIN);
    if !origin.is_empty()
        && !origin.starts_with("chrome-extension://")
        && !origin.starts_with("moz-extension://")
    {
        return Err(ApiError(StatusCode::FORBIDDEN, "only the roost extension may call this".into()));
    }
    let given = get(header::AUTHORIZATION).strip_prefix("Bearer ").unwrap_or("");
    let expected = app
        .state::<AppState>()
        .with_db(settings::extension_token)
        .map_err(internal)?;
    if !constant_time_eq(given.as_bytes(), expected.as_bytes()) {
        return Err(ApiError(
            StatusCode::UNAUTHORIZED,
            "pairing token rejected — copy it again from roost → Settings → Browser extension".into(),
        ));
    }
    Ok(())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Lets the extension check that roost is running and the token is right.
async fn status(State(app): State<AppHandle>, headers: HeaderMap) -> ApiResult {
    authorize(&app, &headers)?;
    Ok(Json(json!({ "app": "roost", "version": env!("CARGO_PKG_VERSION") })).into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum DuplicatePolicy {
    Report,
    Bump,
    Save,
    /// No one to ask (context menu): bump known URLs, save similar content.
    Auto,
}

#[derive(Deserialize)]
struct AddRequest {
    url: String,
    title: Option<String>,
    /// The page's text as the browser sees it (works behind logins).
    /// Missing or empty: roost fetches the URL itself.
    text: Option<String>,
    /// Save just this selected text instead of the page.
    selection: Option<String>,
    on_duplicate: Option<DuplicatePolicy>,
}

async fn add(
    State(app): State<AppHandle>,
    headers: HeaderMap,
    Json(req): Json<AddRequest>,
) -> ApiResult {
    authorize(&app, &headers)?;
    if !(req.url.starts_with("http://") || req.url.starts_with("https://")) {
        return Err(ApiError(StatusCode::BAD_REQUEST, "roost can only save http(s) pages".into()));
    }
    let input = match req.selection.filter(|s| !s.trim().is_empty()) {
        // A selection is a snippet; the page URL goes in the text, not the
        // item's url, so it doesn't count as a copy of the page.
        Some(sel) => Input::Text {
            text: format!("{}\n\nSource: {}", sel.trim(), req.url),
            title: None,
        },
        None => Input::Page {
            url: req.url,
            title: req.title,
            text: req.text.unwrap_or_default(),
        },
    };
    let failed = |e: anyhow::Error| ApiError(StatusCode::UNPROCESSABLE_ENTITY, format!("{e:#}"));
    let policy = req.on_duplicate.unwrap_or(DuplicatePolicy::Report);
    let on_duplicate = match policy {
        DuplicatePolicy::Auto => {
            let body = match pipeline::add_unattended(&app, input).await.map_err(failed)? {
                Unattended::Saved(item) => json!({ "status": "saved", "item": item }),
                Unattended::SavedAnyway { item, like } => {
                    json!({ "status": "saved", "item": item, "similar_to": like })
                }
                Unattended::Bumped(d) => json!({ "status": "bumped", "duplicate": d }),
            };
            return Ok(Json(body).into_response());
        }
        DuplicatePolicy::Report => OnDuplicate::Report,
        DuplicatePolicy::Bump => OnDuplicate::Bump,
        DuplicatePolicy::Save => OnDuplicate::Save,
    };
    let added = pipeline::add(&app, input, on_duplicate).await.map_err(failed)?;
    Ok(Json(added).into_response())
}

#[derive(Deserialize)]
struct BumpRequest {
    id: i64,
}

async fn bump(
    State(app): State<AppHandle>,
    headers: HeaderMap,
    Json(req): Json<BumpRequest>,
) -> ApiResult {
    authorize(&app, &headers)?;
    let item = pipeline::bump(&app, req.id)
        .map_err(|e| ApiError(StatusCode::NOT_FOUND, format!("{e:#}")))?;
    Ok(Json(json!({ "status": "bumped", "item": item })).into_response())
}

#[cfg(test)]
mod tests {
    use super::constant_time_eq;

    #[test]
    fn token_compare() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"abcd"));
        assert!(!constant_time_eq(b"", b"a"));
    }
}
