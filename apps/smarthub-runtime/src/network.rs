use crate::{
    audio::{self, Clip},
    config::{Config, Provider, Tool},
};
use reqwest::{Client, RequestBuilder};
use serde_json::{Value, json};
use std::time::Duration;

pub fn client(config: &Config) -> Result<Client, String> {
    let mut builder = Client::builder()
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(8))
        .pool_max_idle_per_host(2)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("SmartHub/0.1.0");
    if let Some(path) = &config.ca_certificate {
        let bytes = std::fs::read(path).map_err(|e| format!("CA certificate: {e}"))?;
        builder = builder.add_root_certificate(
            reqwest::Certificate::from_der(&bytes).map_err(|_| "Invalid DER certificate")?,
        );
    }
    builder
        .build()
        .map_err(|_| "Could not initialize HTTPS client".into())
}

fn auth(request: RequestBuilder, env: &Option<String>) -> Result<RequestBuilder, String> {
    match env {
        Some(name) => Ok(request.bearer_auth(
            std::env::var(name)
                .map_err(|_| format!("Credential environment variable {name} is not set"))?,
        )),
        None => Ok(request),
    }
}

pub async fn limited(mut response: reqwest::Response, max: usize) -> Result<Vec<u8>, String> {
    if !response.status().is_success() {
        return Err(format!("Remote HTTP {}", response.status().as_u16()));
    }
    if response.content_length().is_some_and(|n| n > max as u64) {
        return Err("Remote response too large".into());
    }
    let mut bytes =
        Vec::with_capacity(response.content_length().unwrap_or(4096).min(max as u64) as usize);
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "Remote body read failed")?
    {
        if bytes.len() + chunk.len() > max {
            return Err("Remote response too large".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn send(request: RequestBuilder) -> Result<reqwest::Response, String> {
    request.send().await.map_err(|e| {
        if e.is_timeout() {
            "Remote request timed out".into()
        } else {
            "Remote transport/TLS failed".into()
        }
    })
}

pub async fn chat(
    client: &Client,
    provider: &Provider,
    messages: &[Value],
) -> Result<String, String> {
    let request = auth(
        client.post(&provider.endpoint).json(
            &json!({"model":provider.model,"messages":messages,"max_tokens":256,"stream":false}),
        ),
        &provider.key_env,
    )?;
    let bytes = limited(send(request).await?, 64 * 1024).await?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| "Invalid completion JSON")?;
    value
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or("Missing completion content".into())
}

pub async fn transcribe(client: &Client, config: &Config, clip: &Clip) -> Result<String, String> {
    let endpoint = config
        .speech
        .stt_endpoint
        .as_ref()
        .ok_or("STT is not configured")?;
    let part = reqwest::multipart::Part::bytes(audio::wav(clip))
        .file_name("speech.wav")
        .mime_str("audio/wav")
        .map_err(|e| e.to_string())?;
    let form = reqwest::multipart::Form::new()
        .text("model", config.speech.stt_model.clone())
        .part("file", part);
    let bytes = limited(
        send(auth(
            client.post(endpoint).multipart(form),
            &config.speech.key_env,
        )?)
        .await?,
        32 * 1024,
    )
    .await?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| "Invalid transcription JSON")?;
    value["text"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 4096)
        .map(str::to_owned)
        .ok_or("Invalid transcription text".into())
}

pub async fn synthesize(client: &Client, config: &Config, text: &str) -> Result<Vec<u8>, String> {
    let endpoint = config
        .speech
        .tts_endpoint
        .as_ref()
        .ok_or("TTS is not configured")?;
    let request=auth(client.post(endpoint).json(&json!({"model":config.speech.tts_model,"voice":config.speech.voice,"input":text,"response_format":"wav"})),&config.speech.key_env)?;
    let bytes = limited(send(request).await?, config.speech.max_response_bytes).await?;
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("TTS response is not WAV".into());
    }
    Ok(bytes)
}

// JSON-only Streamable HTTP MCP subset. SSE and autonomous model tool calls are absent.
pub async fn tool(client: &Client, tool: &Tool, arguments: Value) -> Result<Value, String> {
    let base = || {
        client
            .post(&tool.endpoint)
            .header("Accept", "application/json, text/event-stream")
    };
    let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"smarthub","version":"0.1.0"}}});
    let response = send(auth(base().json(&init), &tool.key_env)?).await?;
    let session = response
        .headers()
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .filter(|v| v.len() <= 256)
        .map(str::to_owned);
    let value: Value = serde_json::from_slice(&limited(response, 64 * 1024).await?)
        .map_err(|_| "Invalid MCP initialize response")?;
    let protocol = value
        .pointer("/result/protocolVersion")
        .and_then(Value::as_str)
        .ok_or("MCP initialize failed")?;
    if !matches!(protocol, "2025-03-26" | "2025-06-18" | "2025-11-25") {
        return Err("Unsupported MCP protocol version".into());
    }
    let request = || {
        let r = base().header("MCP-Protocol-Version", protocol);
        if let Some(s) = &session {
            r.header("Mcp-Session-Id", s)
        } else {
            r
        }
    };
    let initialized = json!({"jsonrpc":"2.0","method":"notifications/initialized"});
    limited(
        send(auth(request().json(&initialized), &tool.key_env)?).await?,
        4096,
    )
    .await?;
    let call = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":tool.name,"arguments":arguments}});
    let response = send(auth(request().json(&call), &tool.key_env)?).await?;
    if response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("text/event-stream"))
    {
        return Err("MCP SSE transport is not implemented".into());
    }
    let value: Value = serde_json::from_slice(&limited(response, 64 * 1024).await?)
        .map_err(|_| "Invalid MCP tool JSON")?;
    if value.get("error").is_some()
        || value.pointer("/result/isError").and_then(Value::as_bool) == Some(true)
    {
        return Err("MCP tool returned an error".into());
    }
    value
        .get("result")
        .cloned()
        .ok_or("MCP result missing".into())
}
