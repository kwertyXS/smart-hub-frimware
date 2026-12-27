use serde::{Deserialize, Serialize};
use std::{fs, net::SocketAddr, path::Path};

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub api: Api,
    pub storage: Storage,
    pub audio: Audio,
    pub speech: Speech,
    pub mqtt: Mqtt,
    pub providers: Vec<Provider>,
    pub routes: Vec<Route>,
    pub tools: Vec<Tool>,
    pub ca_certificate: Option<String>,
    pub benchmark_model_reserve_mib: usize,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Api {
    pub listen: String,
    pub token_env: Option<String>,
    pub max_requests: usize,
}
impl Default for Api {
    fn default() -> Self {
        Self {
            listen: "127.0.0.1:8080".into(),
            token_env: None,
            max_requests: 4,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Storage {
    pub database: String,
    pub history_rows: usize,
    pub event_rows: usize,
}
impl Default for Storage {
    fn default() -> Self {
        Self {
            database: "/var/lib/smarthub/state.sqlite".into(),
            history_rows: 128,
            event_rows: 128,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Audio {
    pub source: String,
    pub pcm_path: Option<String>,
    pub sample_rate: u32,
    pub channels: usize,
    pub pre_roll_ms: usize,
    pub max_utterance_ms: usize,
    pub vad_threshold: f32,
    pub end_silence_ms: usize,
}
impl Default for Audio {
    fn default() -> Self {
        Self {
            source: "silence".into(),
            pcm_path: None,
            sample_rate: 16_000,
            channels: 2,
            pre_roll_ms: 1000,
            max_utterance_ms: 5000,
            vad_threshold: 0.025,
            end_silence_ms: 400,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Speech {
    pub stt_endpoint: Option<String>,
    pub tts_endpoint: Option<String>,
    pub key_env: Option<String>,
    pub stt_model: String,
    pub tts_model: String,
    pub voice: String,
    pub max_response_bytes: usize,
}
impl Default for Speech {
    fn default() -> Self {
        Self {
            stt_endpoint: None,
            tts_endpoint: None,
            key_env: None,
            stt_model: "whisper-1".into(),
            tts_model: "tts-1".into(),
            voice: "alloy".into(),
            max_response_bytes: 512 * 1024,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Mqtt {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub prefix: String,
    pub virtual_device: bool,
}
impl Default for Mqtt {
    fn default() -> Self {
        Self {
            enabled: true,
            host: "127.0.0.1".into(),
            port: 1883,
            prefix: "smarthub".into(),
            virtual_device: false,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Provider {
    pub name: String,
    pub endpoint: String,
    pub model: String,
    pub key_env: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
    pub contains: String,
    pub provider: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    pub name: String,
    pub endpoint: String,
    pub key_env: Option<String>,
}

pub fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
}

pub fn endpoint(value: &str) -> Result<(), String> {
    let url = reqwest::Url::parse(value).map_err(|_| "Invalid endpoint URL")?;
    if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
        return Err("Endpoint credentials/fragments are not supported; use key_env".into());
    }
    let local = matches!(
        url.host_str(),
        Some("localhost" | "127.0.0.1" | "[::1]" | "::1")
    );
    if url.scheme() != "https" && !(url.scheme() == "http" && local) {
        return Err("Use HTTPS for remote endpoints; HTTP is limited to loopback fixtures".into());
    }
    if value.len() > 1024 {
        return Err("Endpoint too long".into());
    }
    Ok(())
}

fn env_name(value: &Option<String>) -> Result<(), String> {
    if let Some(value) = value
        && (value.is_empty()
            || value.len() > 128
            || !value
                .bytes()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_'))
    {
        return Err("Invalid environment variable name".into());
    }
    Ok(())
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, String> {
        let metadata = fs::metadata(path).map_err(|e| format!("Config: {e}"))?;
        if metadata.len() > 64 * 1024 {
            return Err("Config exceeds 64 KiB".into());
        }
        let config: Self = serde_json::from_slice(&fs::read(path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        config.validate()?;
        Ok(config)
    }

    pub fn validate(&self) -> Result<(), String> {
        let address: SocketAddr = self
            .api
            .listen
            .parse()
            .map_err(|_| "API listen must be an IP:port")?;
        env_name(&self.api.token_env)?;
        if !address.ip().is_loopback() && self.api.token_env.is_none() {
            return Err("Non-loopback API requires token_env".into());
        }
        if !(1..=8).contains(&self.api.max_requests)
            || self.storage.history_rows > 512
            || self.storage.history_rows < 8
            || self.storage.event_rows > 512
            || self.storage.event_rows < 8
        {
            return Err("Invalid concurrency/storage bounds".into());
        }
        let a = &self.audio;
        if a.sample_rate != 16_000
            || !(1..=4).contains(&a.channels)
            || a.pre_roll_ms > 2000
            || a.pre_roll_ms >= a.max_utterance_ms
            || !(200..=10_000).contains(&a.max_utterance_ms)
            || !(20..=2000).contains(&a.end_silence_ms)
            || !a.vad_threshold.is_finite()
            || !(0.001..=0.5).contains(&a.vad_threshold)
        {
            return Err("Invalid audio bounds (16 kHz, 1..4 channels, max 10 seconds)".into());
        }
        if !matches!(a.source.as_str(), "silence" | "synthetic" | "pcm_file")
            || (a.source == "pcm_file" && a.pcm_path.is_none())
        {
            return Err("Audio source must be silence, synthetic or pcm_file with pcm_path".into());
        }
        if self.benchmark_model_reserve_mib > 48
            || !(16 * 1024..=2 * 1024 * 1024).contains(&self.speech.max_response_bytes)
        {
            return Err("Invalid model reservation/response bound".into());
        }
        env_name(&self.speech.key_env)?;
        if [
            &self.speech.stt_model,
            &self.speech.tts_model,
            &self.speech.voice,
        ]
        .iter()
        .any(|s| s.is_empty() || s.len() > 128)
        {
            return Err("Invalid speech model/voice name".into());
        }
        for value in [&self.speech.stt_endpoint, &self.speech.tts_endpoint]
            .into_iter()
            .flatten()
        {
            endpoint(value)?;
        }
        if self.providers.len() > 8 || self.routes.len() > 32 || self.tools.len() > 16 {
            return Err("Too many providers/routes/tools".into());
        }
        let mut names = std::collections::HashSet::new();
        for p in &self.providers {
            if !identifier(&p.name) || !names.insert(&p.name) || p.model.len() > 128 {
                return Err("Invalid/duplicate provider".into());
            }
            endpoint(&p.endpoint)?;
            env_name(&p.key_env)?;
        }
        for r in &self.routes {
            if r.contains.is_empty()
                || r.contains.len() > 128
                || !self.providers.iter().any(|p| p.name == r.provider)
            {
                return Err("Invalid route/provider reference".into());
            }
        }
        names.clear();
        for t in &self.tools {
            if !identifier(&t.name) || !names.insert(&t.name) {
                return Err("Invalid/duplicate tool".into());
            }
            endpoint(&t.endpoint)?;
            env_name(&t.key_env)?;
        }
        if !identifier(&self.mqtt.prefix) || self.mqtt.host.len() > 253 {
            return Err("Invalid MQTT configuration".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn configuration_bounds_and_secret_fields() {
        Config::default().validate().unwrap();
        assert!(serde_json::from_str::<Config>(r#"{"api_key":"secret"}"#).is_err());
        let mut c = Config::default();
        c.audio.channels = usize::MAX;
        assert!(c.validate().is_err());
        c = Config::default();
        c.api.listen = "0.0.0.0:8080".into();
        assert!(c.validate().is_err());
        assert!(endpoint("http://example.org/api").is_err());
        assert!(endpoint("https://user:pass@example.org/").is_err());
    }
}
