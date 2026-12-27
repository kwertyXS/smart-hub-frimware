use crate::{
    audio::{Clip, Frontend},
    config::{Config, Provider},
    network,
    store::Store,
};
use rumqttc::{AsyncClient, Event, Incoming, MqttOptions, QoS};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    io::Read,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{Semaphore, mpsc};

macro_rules! metrics {
    ($($name:ident),* $(,)?) => {
        #[derive(Default)] pub struct Metrics { $(pub $name:AtomicU64,)* }
        impl Metrics { pub fn snapshot(&self)->Value { json!({$(stringify!($name):self.$name.load(Ordering::Relaxed),)*}) } }
    }
}
metrics!(
    requests,
    local_commands,
    llm_calls,
    fallbacks,
    tool_calls,
    audio_frames,
    audio_clips,
    dropped_clips,
    stt_calls,
    tts_calls,
    voice_errors,
    mqtt_rx,
    mqtt_tx,
    mqtt_errors,
    timers_fired
);

#[derive(Serialize)]
pub struct Reply {
    pub handler: String,
    pub text: String,
    pub elapsed_ms: u128,
}

pub struct Hub {
    pub config: RwLock<Config>,
    pub config_path: String,
    pub store: Mutex<Store>,
    pub metrics: Metrics,
    pub mqtt_connected: AtomicBool,
    pub last_wav: Mutex<Vec<u8>>,
    pub audio_rms: Mutex<f32>,
    pub requests: Arc<Semaphore>,
    pub clips: mpsc::Sender<Clip>,
    client: reqwest::Client,
    mqtt: Mutex<Option<AsyncClient>>,
    cloud: Semaphore,
    started: Instant,
    model_reservation: Vec<u8>,
}

impl Hub {
    pub fn new(
        config: Config,
        config_path: String,
    ) -> Result<(Arc<Self>, mpsc::Receiver<Clip>), String> {
        config.validate()?;
        let client = network::client(&config)?;
        let store = Store::open(
            &config.storage.database,
            config.storage.history_rows,
            config.storage.event_rows,
        )?;
        let (clips, rx) = mpsc::channel(2);
        let model_reservation = vec![0xa5; config.benchmark_model_reserve_mib * 1024 * 1024];
        std::hint::black_box(&model_reservation);
        let requests = Arc::new(Semaphore::new(config.api.max_requests));
        Ok((
            Arc::new(Self {
                config: RwLock::new(config),
                config_path,
                store: Mutex::new(store),
                metrics: Metrics::default(),
                mqtt_connected: AtomicBool::new(false),
                last_wav: Mutex::new(vec![]),
                audio_rms: Mutex::new(0.0),
                requests,
                clips,
                client,
                mqtt: Mutex::new(None),
                cloud: Semaphore::new(2),
                started: Instant::now(),
                model_reservation,
            }),
            rx,
        ))
    }

    pub fn settings(&self) -> Config {
        self.config.read().unwrap().clone()
    }

    pub fn status(&self) -> Value {
        let config = self.settings();
        json!({"version":env!("CARGO_PKG_VERSION"),"uptime_seconds":self.started.elapsed().as_secs(),
            "metrics":self.metrics.snapshot(),"storage":self.store.lock().unwrap().counts().unwrap_or(json!({})),
            "mqtt_connected":self.mqtt_connected.load(Ordering::Relaxed),
            "audio":{"source":config.audio.source,"channels":config.audio.channels,"sample_rate":config.audio.sample_rate,"rms":*self.audio_rms.lock().unwrap(),"queued_clips":2-self.clips.capacity(),"playback_bytes":self.last_wav.lock().unwrap().len()},
            "benchmark_model_reserve_bytes":self.model_reservation.len(),
            "capabilities":{"http_api":true,"sqlite":true,"provider_fallback":true,"stt_tts_adapters":true,"pcm_vad":true,"mqtt":config.mqtt.enabled,"mcp_json_subset":true,"wake_word_model":false,"aec":false,"speaker_playback":false,"zigbee":false,"matter":false}})
    }

    pub async fn set_device(&self, id: &str, on: bool) -> Result<(), String> {
        self.store.lock().unwrap().set_device(id, on)?;
        let cfg = self.settings();
        self.publish(
            &format!("{}/virtual/set/{id}", cfg.mqtt.prefix),
            json!({"on":on}).to_string(),
        );
        self.store
            .lock()
            .unwrap()
            .event("device", &format!("{id}={on}"))?;
        Ok(())
    }

    fn publish(&self, topic: &str, payload: String) {
        let client = self.mqtt.lock().unwrap().clone();
        if let Some(client) = client {
            if client
                .try_publish(topic, QoS::AtMostOnce, false, payload)
                .is_ok()
            {
                self.metrics.mqtt_tx.fetch_add(1, Ordering::Relaxed);
            } else {
                self.metrics.mqtt_errors.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    pub async fn tool(&self, name: &str, arguments: Value) -> Result<Value, String> {
        let cfg = self.settings();
        let tool = cfg
            .tools
            .iter()
            .find(|t| t.name == name)
            .ok_or("Tool is not configured/allowed")?;
        let _permit = self
            .cloud
            .try_acquire()
            .map_err(|_| "Remote request slots busy")?;
        self.metrics.tool_calls.fetch_add(1, Ordering::Relaxed);
        network::tool(&self.client, tool, arguments).await
    }

    pub async fn text(&self, text: &str) -> Result<Reply, String> {
        self.text_with_priority(text, false).await
    }

    async fn text_with_priority(&self, text: &str, voice: bool) -> Result<Reply, String> {
        let start = Instant::now();
        let text = text.trim();
        if text.is_empty() || text.len() > 4096 {
            return Err("Text must be 1..4096 UTF-8 bytes".into());
        }
        self.metrics.requests.fetch_add(1, Ordering::Relaxed);
        let lower = text.to_lowercase();
        let (handler, reply) = if matches!(lower.as_str(), "статус" | "status") {
            (
                "local/status".into(),
                format!(
                    "Хаб работает {} с; подключение MQTT: {}.",
                    self.started.elapsed().as_secs(),
                    self.mqtt_connected.load(Ordering::Relaxed)
                ),
            )
        } else if (lower.contains("свет") || lower.contains("light"))
            && (lower.contains("включ")
                || lower.contains("выключ")
                || lower.contains("turn on")
                || lower.contains("turn off"))
        {
            let on = !(lower.contains("выключ") || lower.contains("turn off"));
            self.set_device("demo-light", on).await?;
            (
                "local/device".into(),
                format!(
                    "Тестовый свет {}.",
                    if on {
                        "включён"
                    } else {
                        "выключен"
                    }
                ),
            )
        } else if lower.starts_with("таймер ") || lower.starts_with("timer ") {
            let value = lower
                .split_whitespace()
                .find_map(|s| s.parse::<u64>().ok())
                .ok_or("Укажи длительность таймера числом")?;
            let seconds = if lower.contains("мин") {
                value.checked_mul(60).ok_or("Timer duration overflow")?
            } else {
                value
            };
            let id = self
                .store
                .lock()
                .unwrap()
                .timer(seconds, "Голосовой таймер")?;
            (
                "local/timer".into(),
                format!("Таймер {id} установлен на {seconds} с."),
            )
        } else if let Some(rest) = text.strip_prefix("/tool ") {
            let (name, args) = rest.split_once(' ').unwrap_or((rest, "{}"));
            let value = self
                .tool(
                    name,
                    serde_json::from_str(args).map_err(|_| "Invalid tool arguments JSON")?,
                )
                .await?;
            (format!("tool/{name}"), value.to_string())
        } else {
            let _permit = if voice {
                tokio::time::timeout(Duration::from_secs(2), self.cloud.acquire())
                    .await
                    .map_err(|_| "Remote request slots busy")?
                    .map_err(|_| "Remote request slots closed")?
            } else {
                self.cloud
                    .try_acquire()
                    .map_err(|_| "Remote request slots busy")?
            };
            let cfg = self.settings();
            let mut providers: Vec<&Provider> = cfg.providers.iter().collect();
            if let Some(route) = cfg
                .routes
                .iter()
                .find(|r| lower.contains(&r.contains.to_lowercase()))
            {
                providers.sort_by_key(|p| p.name != route.provider);
            }
            let mut messages = self.store.lock().unwrap().history(6)?;
            messages.push(json!({"role":"user","content":text}));
            let mut answer = None;
            let mut last_error = "ИИ-провайдер не настроен".to_string();
            for provider in providers {
                self.metrics.llm_calls.fetch_add(1, Ordering::Relaxed);
                match network::chat(&self.client, provider, &messages).await {
                    Ok(reply) => {
                        answer = Some((format!("provider/{}", provider.name), reply));
                        break;
                    }
                    Err(error) => {
                        last_error = error;
                        self.metrics.fallbacks.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
            answer.ok_or(last_error)?
        };
        if handler.starts_with("local/") {
            self.metrics.local_commands.fetch_add(1, Ordering::Relaxed);
        }
        {
            let store = self.store.lock().unwrap();
            store.message("user", text)?;
            store.message("assistant", &reply)?;
        }
        Ok(Reply {
            handler,
            text: reply,
            elapsed_ms: start.elapsed().as_millis(),
        })
    }

    pub fn start(self: &Arc<Self>, mut clips: mpsc::Receiver<Clip>) -> Result<(), String> {
        let this = self.clone();
        tokio::spawn(async move {
            while let Some(clip) = clips.recv().await {
                let config = this.settings();
                if config.speech.stt_endpoint.is_none() {
                    continue;
                }
                this.metrics.stt_calls.fetch_add(1, Ordering::Relaxed);
                let result = async {
                    let text = network::transcribe(&this.client, &config, &clip).await?;
                    let reply = this.text_with_priority(&text, true).await?;
                    if config.speech.tts_endpoint.is_some() {
                        this.metrics.tts_calls.fetch_add(1, Ordering::Relaxed);
                        let wav = network::synthesize(&this.client, &config, &reply.text).await?;
                        *this.last_wav.lock().unwrap() = wav;
                    }
                    Ok::<(), String>(())
                }
                .await;
                if let Err(error) = result {
                    this.metrics.voice_errors.fetch_add(1, Ordering::Relaxed);
                    let _ = this.store.lock().unwrap().event("voice_error", &error);
                }
            }
        });
        self.start_audio()?;
        self.start_mqtt();
        let this = self.clone();
        tokio::spawn(async move {
            let mut timer = tokio::time::interval(Duration::from_secs(1));
            loop {
                timer.tick().await;
                let expired = this
                    .store
                    .lock()
                    .unwrap()
                    .expire_timers()
                    .unwrap_or_default();
                for event in expired {
                    this.metrics.timers_fired.fetch_add(1, Ordering::Relaxed);
                    let cfg = this.settings();
                    this.publish(
                        &format!("{}/events/timer", cfg.mqtt.prefix),
                        event.to_string(),
                    );
                    let _ = this
                        .store
                        .lock()
                        .unwrap()
                        .event("timer", &event.to_string());
                }
            }
        });
        Ok(())
    }

    fn start_audio(self: &Arc<Self>) -> Result<(), String> {
        let cfg = self.settings().audio;
        let mut file = if cfg.source == "pcm_file" {
            let path = cfg.pcm_path.as_ref().unwrap();
            if !std::fs::metadata(path)
                .map_err(|e| e.to_string())?
                .is_file()
            {
                return Err("PCM source must be a regular file".into());
            }
            Some(std::fs::File::open(path).map_err(|e| e.to_string())?)
        } else {
            None
        };
        let this = self.clone();
        tokio::spawn(async move {
            let mut frontend = Frontend::new(cfg.clone());
            let mut frame = vec![1i16; cfg.sample_rate as usize * cfg.channels / 50];
            let mut raw = vec![0u8; frame.len() * 2];
            let mut random = 17u32;
            let mut index = 0u64;
            let mut interval = tokio::time::interval(Duration::from_millis(20));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                if let Some(file) = &mut file {
                    if file.read_exact(&mut raw).is_ok() {
                        for (sample, bytes) in frame.iter_mut().zip(raw.as_chunks::<2>().0) {
                            *sample = i16::from_le_bytes([bytes[0], bytes[1]]);
                        }
                    } else {
                        frame.fill(0);
                    }
                } else {
                    let active = cfg.source == "synthetic" && index % 125 < 60;
                    for sample in &mut frame {
                        random = random.wrapping_mul(1664525).wrapping_add(1013904223);
                        *sample = if active {
                            ((random >> 16) as i16) / 4
                        } else {
                            0
                        };
                    }
                }
                if let Some(clip) = frontend.process(&mut frame) {
                    this.metrics.audio_clips.fetch_add(1, Ordering::Relaxed);
                    if this.clips.try_send(clip).is_err() {
                        this.metrics.dropped_clips.fetch_add(1, Ordering::Relaxed);
                    }
                }
                *this.audio_rms.lock().unwrap() = frontend.rms;
                this.metrics.audio_frames.fetch_add(1, Ordering::Relaxed);
                index += 1;
            }
        });
        Ok(())
    }

    fn start_mqtt(self: &Arc<Self>) {
        let cfg = self.settings().mqtt;
        if !cfg.enabled {
            return;
        }
        let mut options = MqttOptions::new(
            format!("smarthub-{}", std::process::id()),
            cfg.host,
            cfg.port,
        );
        options.set_keep_alive(Duration::from_secs(5));
        options.set_max_packet_size(16 * 1024, 16 * 1024);
        options.set_inflight(8);
        let (client, mut eventloop) = AsyncClient::new(options, 16);
        *self.mqtt.lock().unwrap() = Some(client.clone());
        let this = self.clone();
        tokio::spawn(async move {
            loop {
                match eventloop.poll().await {
                    Ok(Event::Incoming(Incoming::ConnAck(_))) => {
                        this.mqtt_connected.store(true, Ordering::Relaxed);
                        let _ = client
                            .try_subscribe(format!("{}/state/+", cfg.prefix), QoS::AtMostOnce);
                        if cfg.virtual_device {
                            let _ = client.try_subscribe(
                                format!("{}/virtual/set/+", cfg.prefix),
                                QoS::AtMostOnce,
                            );
                        }
                    }
                    Ok(Event::Incoming(Incoming::Publish(packet))) => {
                        this.metrics.mqtt_rx.fetch_add(1, Ordering::Relaxed);
                        if let Ok(value) = serde_json::from_slice::<Value>(&packet.payload)
                            && let Some(on) = value["on"].as_bool()
                        {
                            if let Some(id) =
                                packet.topic.strip_prefix(&format!("{}/state/", cfg.prefix))
                            {
                                let _ = this.store.lock().unwrap().set_device(id, on);
                            }
                            if cfg.virtual_device
                                && let Some(id) = packet
                                    .topic
                                    .strip_prefix(&format!("{}/virtual/set/", cfg.prefix))
                            {
                                let _ = client.try_publish(
                                    format!("{}/state/{id}", cfg.prefix),
                                    QoS::AtMostOnce,
                                    false,
                                    packet.payload,
                                );
                            }
                        }
                    }
                    Ok(_) => {}
                    Err(_) => {
                        this.mqtt_connected.store(false, Ordering::Relaxed);
                        this.metrics.mqtt_errors.fetch_add(1, Ordering::Relaxed);
                        tokio::time::sleep(Duration::from_millis(500)).await;
                    }
                }
            }
        });
    }
}
