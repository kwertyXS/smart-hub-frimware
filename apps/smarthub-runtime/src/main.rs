mod api;
mod audio;
mod benchmark;
mod config;
mod fixture;
mod hub;
mod network;
mod server;
mod store;

use config::Config;
use std::{path::Path, process::ExitCode};

pub fn install_crypto() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}

fn option(args: &[String], name: &str, default: &str) -> String {
    args.windows(2)
        .find(|a| a[0] == name)
        .map(|a| a[1].clone())
        .unwrap_or_else(|| default.into())
}
fn number(args: &[String], name: &str, default: u64) -> Result<u64, String> {
    option(args, name, &default.to_string())
        .parse()
        .map_err(|_| format!("Invalid {name}"))
}

async fn shutdown() {
    #[cfg(unix)]
    {
        if let Ok(mut signal) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            tokio::select! { _=signal.recv()=>{},_=tokio::signal::ctrl_c()=>{} }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

async fn run(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str).unwrap_or("help") {
        "serve" => {
            let path = option(args, "--config", "/etc/smarthub/config.json");
            let config = Config::load(Path::new(&path))?;
            if let Some(name) = &config.api.token_env
                && std::env::var(name).unwrap_or_default().is_empty()
            {
                return Err(format!(
                    "API credential environment variable {name} is missing"
                ));
            }
            let listener = tokio::net::TcpListener::bind(&config.api.listen)
                .await
                .map_err(|e| e.to_string())?;
            let address = listener.local_addr().map_err(|e| e.to_string())?;
            let (hub, clips) = hub::Hub::new(config, path)?;
            hub.start(clips)?;
            println!("HUB_READY http://{address}");
            tokio::select! { result=server::serve(listener,api::router(hub),None)=>result, _=shutdown()=>Ok(()) }
        }
        "fixture" => {
            let directory = option(args, "--directory", "/run/smarthub-fixture");
            let https_port = u16::try_from(number(args, "--https-port", 9443)?)
                .map_err(|_| "Invalid HTTPS port")?;
            let failure_port = u16::try_from(number(args, "--failure-port", 9081)?)
                .map_err(|_| "Invalid failure port")?;
            tokio::select! { result=fixture::run(Path::new(&directory),https_port,failure_port)=>result,_=shutdown()=>Ok(()) }
        }
        "prepare-bench" => benchmark::prepare(
            Path::new(&option(args, "--output", "/run/smarthub-bench.json")),
            number(args, "--reserve-mib", 0)? as usize,
        ),
        "exercise" => {
            benchmark::exercise(
                &option(args, "--base", "http://127.0.0.1:8080"),
                u32::try_from(number(args, "--pid", 0)?).map_err(|_| "Invalid PID")?,
                number(args, "--seconds", 10)?,
                number(args, "--clients", 4)? as usize,
                Path::new(&option(args, "--report", "/tmp/smarthub-benchmark.json")),
            )
            .await
        }
        "print-config" => {
            println!(
                "{}",
                serde_json::to_string_pretty(&Config::default()).unwrap()
            );
            Ok(())
        }
        "check-config" => {
            Config::load(Path::new(&option(
                args,
                "--config",
                "/etc/smarthub/config.json",
            )))?;
            println!("Configuration valid");
            Ok(())
        }
        "ctl" => {
            let base = option(args, "--base", "http://127.0.0.1:8080");
            config::endpoint(&base)?;
            let client = reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(15))
                .build()
                .map_err(|e| e.to_string())?;
            let action = args.get(1).map(String::as_str).unwrap_or("status");
            let mut request=match action {
                "health"=>client.get(format!("{base}/health")),
                "status"=>client.get(format!("{base}/api/status")),
                "history"=>client.get(format!("{base}/api/history")),
                "text"=>client.post(format!("{base}/api/text")).json(&serde_json::json!({"text":args.get(2).ok_or("ctl text needs a quoted command")?})),
                _=>return Err("ctl supports health, status, history and text".into()),
            };
            if let Ok(token) = std::env::var("SMARTHUB_API_TOKEN") {
                request = request.bearer_auth(token);
            }
            let response = request.send().await.map_err(|e| e.to_string())?;
            let value: serde_json::Value =
                serde_json::from_slice(&network::limited(response, 128 * 1024).await?)
                    .map_err(|e| e.to_string())?;
            println!("{}", serde_json::to_string_pretty(&value).unwrap());
            Ok(())
        }
        "--version" => {
            println!("smarthub-runtime {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "help" | "--help" => {
            println!(
                "SmartHub runtime prototype\nCommands:\n  serve [--config FILE]\n  ctl status|history|text TEXT [--base URL]\n  print-config\n  check-config --config FILE\n  fixture [--directory DIR]\n  prepare-bench --output FILE [--reserve-mib N]\n  exercise --pid PID [--seconds 10] [--clients 4] [--report FILE]"
            );
            Ok(())
        }
        _ => Err("Unknown command; use --help".into()),
    }
}

fn main() -> ExitCode {
    let args = match std::env::args_os()
        .skip(1)
        .map(|s| s.into_string().map_err(|_| "Arguments must be UTF-8"))
        .collect::<Result<Vec<_>, _>>()
    {
        Ok(args) => args,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    install_crypto();
    let result = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(2)
        .thread_stack_size(512 * 1024)
        .enable_all()
        .build()
        .map_err(|e| e.to_string())
        .and_then(|rt| rt.block_on(run(&args)));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("smarthub-runtime: {error}");
            ExitCode::FAILURE
        }
    }
}
