#![forbid(unsafe_code)]

mod api;
mod auth;
pub mod cascade;
mod config;
mod control;
mod hub;
mod media;
mod sharing;
mod store;
mod ws;

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json, Router,
};
pub use config::Config;
use hub::Hub;
use serde_json::json;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

type Result<T> = std::result::Result<T, ApiError>;

#[derive(Debug, Clone, Copy)]
pub struct ApiError(StatusCode, &'static str);
impl ApiError {
    const INTERNAL: Self = Self(StatusCode::INTERNAL_SERVER_ERROR, "internal_error");
    const OPENID: Self = Self(StatusCode::UNAUTHORIZED, "invalid_openid");
    const TICKET: Self = Self(StatusCode::UNAUTHORIZED, "invalid_ticket");
    const MISSING: Self = Self(StatusCode::NOT_FOUND, "meeting_not_found");
    fn bad(reason: &'static str) -> Self {
        Self(StatusCode::BAD_REQUEST, reason)
    }
    fn conflict(reason: &'static str) -> Self {
        Self(StatusCode::CONFLICT, reason)
    }
    fn forbidden(reason: &'static str) -> Self {
        Self(StatusCode::FORBIDDEN, reason)
    }
}
impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.1)
    }
}
impl std::error::Error for ApiError {}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.0,
            Json(json!({"error":self.1,"code":self.1,"message":self.1})),
        )
            .into_response()
    }
}
impl From<rusqlite::Error> for ApiError {
    fn from(e: rusqlite::Error) -> Self {
        tracing::error!("SQLite: {e}");
        Self::INTERNAL
    }
}
impl From<serde_json::Error> for ApiError {
    fn from(e: serde_json::Error) -> Self {
        tracing::error!("Meeting data: {e}");
        Self::INTERNAL
    }
}
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

#[derive(Clone)]
struct App {
    mesh: Arc<cascade::Mesh>,
    shutdown: Arc<tokio::sync::watch::Sender<()>>,
    config: Arc<Config>,
    http: reqwest::Client,
    hub: Arc<Mutex<Hub>>,
}

impl App {
    // No database I/O on the async reactor, no network waits inside a room transition.
    async fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Hub, &Config) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let app = self.clone();
        tokio::task::spawn_blocking(move || {
            let mut hub = app.hub.lock().map_err(|_| ApiError::INTERNAL)?;
            f(&mut hub, &app.config)
        })
        .await
        .map_err(|_| ApiError::INTERNAL)?
    }
}

pub async fn router(mut config: Config) -> std::result::Result<Router, Box<dyn std::error::Error>> {
    config.init()?;
    #[cfg(feature = "sfu")]
    {
        let engine = hagency_meet_sfu::SfuEngine::bind(config.sfu_config()).await?;
        if config.cascade_bridge.is_none() {
            config.set_cascade_bridge(Arc::new(media::SfuCascadeBridge(engine.clone())));
        }
        config.engine = Some(engine);
    }
    let hub = Arc::new(Mutex::new(Hub::new(&config)?));
    let weak = Arc::downgrade(&hub);
    tokio::spawn(async move {
        let mut timer = tokio::time::interval(Duration::from_secs(15));
        loop {
            timer.tick().await;
            let Some(hub) = weak.upgrade() else { break };
            let result = tokio::task::spawn_blocking(move || {
                hub.lock().map_err(|_| ApiError::INTERNAL)?.sweep()
            })
            .await;
            if !matches!(result, Ok(Ok(()))) {
                tracing::error!("meeting cleanup failed")
            }
        }
    });
    let mesh = hub.lock().unwrap().mesh.clone();
    let app = App {
        mesh,
        shutdown: Arc::new(tokio::sync::watch::channel(()).0),
        config: Arc::new(config),
        hub,
        http: reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .build()?,
    };
    cascade::start(&app);
    Ok(api::routes().with_state(app))
}
