use crate::config::{Config, Provider, Route, Tool};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

pub fn process_memory(pid: u32) -> Value {
    let mut result = json!({"pid":pid});
    if let Ok(status) = fs::read_to_string(format!("/proc/{pid}/status")) {
        for (field, key) in [
            ("VmRSS:", "rss_kib"),
            ("VmHWM:", "hwm_kib"),
            ("VmSize:", "vsz_kib"),
            ("Threads:", "threads"),
        ] {
            if let Some(value) = status
                .lines()
                .find(|line| line.starts_with(field))
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|n| n.parse::<u64>().ok())
            {
                result[key] = json!(value);
            }
        }
    }
    if let Ok(status) = fs::read_to_string(format!("/proc/{pid}/smaps_rollup"))
        && let Some(value) = status
            .lines()
            .find(|line| line.starts_with("Pss:"))
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|n| n.parse::<u64>().ok())
    {
        result["pss_kib"] = json!(value);
    }
    result
}

pub fn system_memory() -> Value {
    let mut value = json!({});
    if let Ok(info) = fs::read_to_string("/proc/meminfo") {
        for line in info.lines() {
            let mut fields = line.split_whitespace();
            let name = fields.next().unwrap_or("").trim_end_matches(':');
            if matches!(
                name,
                "MemTotal"
                    | "MemFree"
                    | "MemAvailable"
                    | "Cached"
                    | "Buffers"
                    | "Slab"
                    | "SReclaimable"
                    | "SwapTotal"
                    | "SwapFree"
            ) && let Some(n) = fields.next().and_then(|n| n.parse::<u64>().ok())
            {
                value[name] = json!(n);
            }
        }
    }
    value
}

pub fn prepare(path: &Path, reserve: usize) -> Result<(), String> {
    let mut cfg = Config::default();
    cfg.storage.database = "/tmp/smarthub-bench.sqlite".into();
    cfg.audio.source = "synthetic".into();
    cfg.benchmark_model_reserve_mib = reserve;
    cfg.ca_certificate = Some("/run/smarthub-fixture/ca.der".into());
    cfg.speech.key_env = Some("SMARTHUB_FIXTURE_API_KEY".into());
    cfg.speech.stt_endpoint = Some("https://localhost:9443/v1/audio/transcriptions".into());
    cfg.speech.tts_endpoint = Some("https://localhost:9443/v1/audio/speech".into());
    cfg.mqtt.virtual_device = true;
    cfg.mqtt.prefix = "smarthub-bench".into();
    cfg.providers = vec![
        Provider {
            name: "broken-primary".into(),
            endpoint: "http://127.0.0.1:9081/v1/chat/completions".into(),
            model: "fixture".into(),
            key_env: None,
        },
        Provider {
            name: "fixture-tls".into(),
            endpoint: "https://localhost:9443/v1/chat/completions".into(),
            model: "fixture".into(),
            key_env: Some("SMARTHUB_FIXTURE_API_KEY".into()),
        },
    ];
    cfg.routes = vec![Route {
        contains: "срочно".into(),
        provider: "fixture-tls".into(),
    }];
    cfg.tools = vec![Tool {
        name: "weather".into(),
        endpoint: "https://localhost:9443/mcp".into(),
        key_env: Some("SMARTHUB_FIXTURE_API_KEY".into()),
    }];
    cfg.validate()?;
    fs::write(path, serde_json::to_vec_pretty(&cfg).unwrap()).map_err(|e| e.to_string())
}

pub async fn exercise(
    base: &str,
    pid: u32,
    seconds: u64,
    clients: usize,
    path: &Path,
) -> Result<(), String> {
    if pid < 2 || process_memory(pid).get("rss_kib").is_none() {
        return Err("Benchmark needs a live runtime PID".into());
    }
    if !(1..=8).contains(&clients) || !(3..=120).contains(&seconds) {
        return Err("Benchmark bounds: 1..8 clients, 3..120 seconds".into());
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|e| e.to_string())?;
    let initial: Value = client
        .get(format!("{base}/api/status"))
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let before = system_memory();
    let running = Arc::new(AtomicBool::new(true));
    let ok = Arc::new(AtomicU64::new(0));
    let busy = Arc::new(AtomicU64::new(0));
    let errors = Arc::new(AtomicU64::new(0));
    let samples = Arc::new(Mutex::new(Vec::with_capacity(seconds as usize * 10 + 2)));
    let r = running.clone();
    let out = samples.clone();
    let sampler = tokio::spawn(async move {
        while r.load(Ordering::Relaxed) {
            out.lock()
                .unwrap()
                .push(json!({"process":process_memory(pid),"system":system_memory()}));
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    });
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut jobs = vec![];
    for id in 0..clients {
        let client = client.clone();
        let base = base.to_owned();
        let ok = ok.clone();
        let busy = busy.clone();
        let errors = errors.clone();
        jobs.push(tokio::spawn(async move {
            let mut sequence = id;
            while Instant::now() < deadline {
                let text = match sequence % 8 {
                    0 => "включи свет".to_string(),
                    1 => "выключи свет".to_string(),
                    2 => "таймер 1 секунд".to_string(),
                    3 => "/tool weather {}".to_string(),
                    4 => "статус".to_string(),
                    _ => format!("расскажи о хабе {}", "тест ".repeat(280)),
                };
                match client
                    .post(format!("{base}/api/text"))
                    .json(&json!({"text":text}))
                    .send()
                    .await
                {
                    Ok(response) => {
                        let status = response.status();
                        let bytes = response.bytes().await;
                        if status.is_success() && bytes.is_ok() {
                            ok.fetch_add(1, Ordering::Relaxed);
                        } else if status.as_u16() == 503
                            || (status.as_u16() == 400
                                && bytes.as_ref().is_ok_and(|b| {
                                    String::from_utf8_lossy(b).contains("Timer limit reached")
                                }))
                        {
                            busy.fetch_add(1, Ordering::Relaxed);
                        } else {
                            errors.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    Err(_) => {
                        errors.fetch_add(1, Ordering::Relaxed);
                    }
                }
                sequence += 1;
                tokio::time::sleep(Duration::from_millis(40)).await;
            }
        }));
    }
    for job in jobs {
        job.await.map_err(|e| e.to_string())?;
    }
    running.store(false, Ordering::Relaxed);
    let _ = sampler.await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let final_status: Value = client
        .get(format!("{base}/api/status"))
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let samples = samples.lock().unwrap();
    let peak = samples
        .iter()
        .filter_map(|s| s.pointer("/process/rss_kib").and_then(Value::as_u64))
        .max()
        .unwrap_or(0);
    let available = samples
        .iter()
        .filter_map(|s| s.pointer("/system/MemAvailable").and_then(Value::as_u64))
        .min()
        .unwrap_or(0);
    let report = json!({"scenario":"synthetic PCM + real HTTP/TLS/SQLite/MQTT clients + loopback speech/LLM/MCP fixtures","clients":clients,"seconds":seconds,"ok":ok.load(Ordering::Relaxed),"backpressure":busy.load(Ordering::Relaxed),"errors":errors.load(Ordering::Relaxed),"runtime_peak_sampled_rss_kib":peak,"system_min_available_kib":available,"initial_status":initial,"final_status":final_status,"system_before":before,"system_after":system_memory(),"samples":*samples});
    fs::write(path, serde_json::to_vec_pretty(&report).unwrap()).map_err(|e| e.to_string())?;
    println!("RUNTIME_BENCHMARK_BEGIN\n{}\nRUNTIME_BENCHMARK_END", report);
    let metrics = &report["final_status"]["metrics"];
    if report["ok"].as_u64().unwrap_or(0) == 0
        || report["errors"].as_u64().unwrap_or(0) > 0
        || metrics["fallbacks"].as_u64().unwrap_or(0) == 0
        || metrics["tool_calls"].as_u64().unwrap_or(0) == 0
        || metrics["stt_calls"].as_u64().unwrap_or(0) == 0
        || metrics["tts_calls"].as_u64().unwrap_or(0) == 0
        || report["final_status"]["audio"]["playback_bytes"]
            .as_u64()
            .unwrap_or(0)
            < 44
        || metrics["mqtt_rx"].as_u64().unwrap_or(0) == 0
    {
        return Err("One or more benchmark paths did not complete".into());
    }
    Ok(())
}
