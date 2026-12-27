use crate::{
    audio,
    config::{Provider, Route, Tool},
    hub::Hub,
};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, State},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post, put},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

pub struct Error(pub String);
impl From<String> for Error {
    fn from(value: String) -> Self {
        Self(value)
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let code = if self.0.contains("busy") {
            StatusCode::SERVICE_UNAVAILABLE
        } else if self.0.starts_with("Remote") {
            StatusCode::BAD_GATEWAY
        } else {
            StatusCode::BAD_REQUEST
        };
        (code, Json(json!({"error":self.0}))).into_response()
    }
}

async fn guard(
    State(hub): State<Arc<Hub>>,
    request: axum::extract::Request,
    next: Next,
) -> Response {
    if let Some(name) = &hub.settings().api.token_env {
        let expected = std::env::var(name).unwrap_or_default();
        if expected.is_empty()
            || request
                .headers()
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                != Some(format!("Bearer {expected}").as_str())
        {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({"error":"Authentication required"})),
            )
                .into_response();
        }
    }
    let Ok(_permit) = hub.requests.clone().try_acquire_owned() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"error":"Request slots busy"})),
        )
            .into_response();
    };
    match tokio::time::timeout(std::time::Duration::from_secs(20), next.run(request)).await {
        Ok(response) => response,
        Err(_) => (
            StatusCode::GATEWAY_TIMEOUT,
            Json(json!({"error":"Request deadline exceeded"})),
        )
            .into_response(),
    }
}

pub fn router(hub: Arc<Hub>) -> Router {
    let api = Router::new()
        .route("/api/status", get(status))
        .route("/api/text", post(text))
        .route("/api/devices", get(devices))
        .route("/api/devices/{id}", put(device))
        .route("/api/history", get(history))
        .route("/api/config", get(config).put(update_config))
        .route("/api/tools/call", post(tool))
        .route("/api/audio", post(audio_upload))
        .route("/api/audio/last", get(audio_last))
        .layer(middleware::from_fn_with_state(hub.clone(), guard));
    Router::new()
        .route(
            "/",
            get(|| async { Html(include_str!("../web/index.html")) }),
        )
        .route("/health", get(|| async { Json(json!({"ok":true})) }))
        .merge(api)
        .layer(DefaultBodyLimit::max(2 * 1024 * 1024))
        .with_state(hub)
}

async fn status(State(hub): State<Arc<Hub>>) -> Json<Value> {
    let mut value = hub.status();
    value["process"] = crate::benchmark::process_memory(std::process::id());
    Json(value)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Text {
    text: String,
}
async fn text(
    State(hub): State<Arc<Hub>>,
    Json(input): Json<Text>,
) -> Result<Json<crate::hub::Reply>, Error> {
    Ok(Json(hub.text(&input.text).await?))
}
async fn devices(State(hub): State<Arc<Hub>>) -> Result<Json<Value>, Error> {
    Ok(Json(json!(hub.store.lock().unwrap().devices()?)))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeviceState {
    on: bool,
}
async fn device(
    State(hub): State<Arc<Hub>>,
    Path(id): Path<String>,
    Json(value): Json<DeviceState>,
) -> Result<Json<Value>, Error> {
    hub.set_device(&id, value.on).await?;
    Ok(Json(json!({"id":id,"on":value.on})))
}
async fn history(State(hub): State<Arc<Hub>>) -> Result<Json<Value>, Error> {
    Ok(Json(json!(hub.store.lock().unwrap().history(32)?)))
}
async fn config(State(hub): State<Arc<Hub>>) -> Json<Value> {
    Json(serde_json::to_value(hub.settings()).unwrap())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Routing {
    providers: Vec<Provider>,
    routes: Vec<Route>,
    tools: Vec<Tool>,
    #[serde(default)]
    speech: Option<crate::config::Speech>,
}
async fn update_config(
    State(hub): State<Arc<Hub>>,
    Json(routing): Json<Routing>,
) -> Result<Json<Value>, Error> {
    let mut guard = hub.config.write().unwrap();
    let mut next = guard.clone();
    next.providers = routing.providers;
    next.routes = routing.routes;
    next.tools = routing.tools;
    if let Some(speech) = routing.speech {
        next.speech = speech;
    }
    next.validate()?;
    let bytes = serde_json::to_vec_pretty(&next).map_err(|e| e.to_string())?;
    if bytes.len() > 64 * 1024 {
        return Err(Error("Configuration exceeds 64 KiB".into()));
    }
    let path = std::path::Path::new(&hub.config_path);
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(temporary, path).map_err(|e| e.to_string())?;
    *guard = next;
    Ok(Json(json!({"ok":true})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ToolCall {
    name: String,
    #[serde(default)]
    arguments: Value,
}
async fn tool(
    State(hub): State<Arc<Hub>>,
    Json(input): Json<ToolCall>,
) -> Result<Json<Value>, Error> {
    Ok(Json(hub.tool(&input.name, input.arguments).await?))
}
async fn audio_upload(State(hub): State<Arc<Hub>>, bytes: Bytes) -> Result<Json<Value>, Error> {
    if hub.settings().speech.stt_endpoint.is_none() {
        return Err(Error("STT endpoint is not configured".into()));
    }
    let clip = audio::parse_wav(&bytes)?;
    hub.clips
        .try_send(clip)
        .map_err(|_| "Audio queue busy".to_string())?;
    Ok(Json(json!({"queued":true})))
}
async fn audio_last(State(hub): State<Arc<Hub>>) -> Response {
    let wav = hub.last_wav.lock().unwrap().clone();
    if wav.is_empty() {
        return StatusCode::NO_CONTENT.into_response();
    }
    (
        [
            (header::CONTENT_TYPE, "audio/wav"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        wav,
    )
        .into_response()
}
