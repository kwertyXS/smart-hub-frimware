use crate::{
    audio::{self, Clip},
    server,
};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{
        HeaderMap, StatusCode,
        header::{AUTHORIZATION, CONTENT_TYPE},
    },
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::net::TcpListener;

#[derive(Default)]
struct Fixture {
    transcriptions: AtomicU64,
}
fn authorized(headers: &HeaderMap) -> bool {
    headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()) == Some("Bearer local-fixture")
}
fn denied() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({"error":"fixture authorization"})),
    )
        .into_response()
}

async fn completion(headers: HeaderMap, Json(input): Json<Value>) -> Response {
    if !authorized(&headers) {
        return denied();
    }
    if !input["messages"].is_array() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    tokio::time::sleep(Duration::from_millis(25)).await;
    Json(json!({"choices":[{"message":{"role":"assistant","content":format!("Тестовый ответ локального HTTPS-стенда. {}","данные ".repeat(900))}}]})).into_response()
}
async fn transcription(
    State(state): State<Arc<Fixture>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !authorized(&headers) {
        return denied();
    }
    if !body.windows(4).any(|w| w == b"WAVE") {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let id = state.transcriptions.fetch_add(1, Ordering::Relaxed);
    let text = if id % 2 == 0 {
        "включи свет"
    } else {
        "расскажи о тестовом хабе"
    };
    Json(json!({"text":text,"fixture":true})).into_response()
}
async fn synthesis(headers: HeaderMap, Json(_): Json<Value>) -> Response {
    if !authorized(&headers) {
        return denied();
    }
    // Deliberate silence, not a speech model or a recording.
    (
        [(CONTENT_TYPE, "audio/wav")],
        audio::wav(&Clip {
            samples: vec![0; 6400],
            sample_rate: 16_000,
            channels: 1,
        }),
    )
        .into_response()
}
async fn mcp(headers: HeaderMap, Json(input): Json<Value>) -> Response {
    if !authorized(&headers) {
        return denied();
    }
    let id = input.get("id").cloned().unwrap_or(Value::Null);
    match input["method"].as_str().unwrap_or("") {
        "initialize"=>([("mcp-session-id","smarthub-fixture-session")],Json(json!({"jsonrpc":"2.0","id":id,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"local-fixture","version":"0.1.0"}}}))).into_response(),
        method if headers.get("mcp-session-id").and_then(|v|v.to_str().ok())==Some("smarthub-fixture-session")=>match method {
            "notifications/initialized"=>StatusCode::ACCEPTED.into_response(),
            "tools/call" if input.pointer("/params/name").and_then(Value::as_str)==Some("weather")=>Json(json!({"jsonrpc":"2.0","id":id,"result":{"content":[{"type":"text","text":"Тестовый прогноз: +20°C. Реальный погодный сервис не подключён."}]}})).into_response(),
            _=>Json(json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Unknown fixture method/tool"}})).into_response(),
        },
        _=>StatusCode::BAD_REQUEST.into_response(),
    }
}

pub fn router() -> Router {
    Router::new()
        .route("/health", get(|| async { Json(json!({"fixture":true})) }))
        .route("/v1/chat/completions", post(completion))
        .route("/v1/audio/transcriptions", post(transcription))
        .route("/v1/audio/speech", post(synthesis))
        .route("/mcp", post(mcp))
        .route("/oversize", post(|| async { vec![b'x'; 128 * 1024] }))
        .layer(DefaultBodyLimit::max(2 * 1024 * 1024))
        .with_state(Arc::new(Fixture::default()))
}

pub fn tls(directory: &Path) -> Result<tokio_rustls::TlsAcceptor, String> {
    let certified =
        rcgen::generate_simple_self_signed(vec!["localhost".into(), "127.0.0.1".into()])
            .map_err(|e| e.to_string())?;
    std::fs::create_dir_all(directory).map_err(|e| e.to_string())?;
    std::fs::write(directory.join("ca.der"), certified.cert.der()).map_err(|e| e.to_string())?;
    let key = rustls::pki_types::PrivatePkcs8KeyDer::from(certified.signing_key.serialize_der());
    let config = rustls::ServerConfig::builder_with_provider(
        rustls::crypto::aws_lc_rs::default_provider().into(),
    )
    .with_safe_default_protocol_versions()
    .map_err(|e| e.to_string())?
    .with_no_client_auth()
    .with_single_cert(vec![certified.cert.der().clone()], key.into())
    .map_err(|e| e.to_string())?;
    // The private test key exists only in this process's memory.
    Ok(tokio_rustls::TlsAcceptor::from(Arc::new(config)))
}

pub async fn run(directory: &Path, https_port: u16, failure_port: u16) -> Result<(), String> {
    let tls = tls(directory)?;
    let https = TcpListener::bind(("127.0.0.1", https_port))
        .await
        .map_err(|e| e.to_string())?;
    let http = TcpListener::bind(("127.0.0.1", failure_port))
        .await
        .map_err(|e| e.to_string())?;
    let fail = Router::new().fallback(|| async {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"fixture":"deliberate primary provider failure"})),
        )
    });
    tokio::spawn(server::serve(http, fail, None));
    println!("FIXTURE_READY");
    server::serve(https, router(), Some(tls)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::{Config, Provider, Tool},
        network,
    };
    #[tokio::test]
    async fn verified_tls_protocols_and_response_limit() {
        crate::install_crypto();
        let directory =
            std::env::temp_dir().join(format!("smarthub-fixture-{}", std::process::id()));
        let tls = tls(&directory).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(server::serve(listener, router(), Some(tls)));
        let mut cfg = Config {
            ca_certificate: Some(directory.join("ca.der").to_string_lossy().into()),
            ..Config::default()
        };
        let client = network::client(&cfg).unwrap();
        // Header-only test credential, no secret is persisted.
        let provider = Provider {
            name: "fixture".into(),
            endpoint: format!("https://localhost:{port}/v1/chat/completions"),
            model: "fixture".into(),
            key_env: None,
        };
        assert!(
            network::chat(&client, &provider, &[])
                .await
                .unwrap_err()
                .contains("401")
        );
        let response = client
            .post(&provider.endpoint)
            .bearer_auth("local-fixture")
            .json(&json!({"messages":[]}))
            .send()
            .await
            .unwrap();
        assert!(network::limited(response, 64 * 1024).await.unwrap().len() > 4096);
        let response = client
            .post(format!("https://localhost:{port}/oversize"))
            .send()
            .await
            .unwrap();
        assert!(network::limited(response, 64 * 1024).await.is_err());
        cfg.ca_certificate = None;
        assert!(
            network::client(&cfg)
                .unwrap()
                .get(format!("https://localhost:{port}/health"))
                .send()
                .await
                .is_err()
        );
        let _ = Tool {
            name: "weather".into(),
            endpoint: format!("https://localhost:{port}/mcp"),
            key_env: None,
        };
        server.abort();
        let _ = std::fs::remove_dir_all(directory);
    }
}
