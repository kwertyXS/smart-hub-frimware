#!/usr/bin/env python3
"""Exercise the runtime's actual HTTP/TLS/speech/tool/storage paths on loopback."""
import argparse
import concurrent.futures
import io
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import time
import urllib.error
import urllib.request
import wave

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--binary", type=Path, default=Path("apps/smarthub-runtime/target/debug/smarthub-runtime"))
args = parser.parse_args()
binary = str(args.binary.resolve())


def port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def stop(process):
    if process is not None and process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()


with tempfile.TemporaryDirectory(prefix="smarthub-integration-") as temporary:
    directory = Path(temporary)
    fixture_port, failure_port, api_port = port(), port(), port()
    base = f"http://127.0.0.1:{api_port}"
    token = "local-api-test-token"
    fixture_log = (directory / "fixture.log").open("w+")
    runtime_log = (directory / "runtime.log").open("w+")
    fixture = runtime = None

    def request(path, data=None, method=None, auth=True, raw=False):
        headers = {"Authorization": f"Bearer {token}"} if auth else {}
        if data is not None:
            headers["Content-Type"] = "audio/wav" if raw else "application/json"
            data = data if raw else json.dumps(data).encode()
        req = urllib.request.Request(base + path, data=data, method=method, headers=headers)
        try:
            with urllib.request.urlopen(req, timeout=15) as response:
                body = response.read()
                return response.status, body if raw else json.loads(body)
        except urllib.error.HTTPError as error:
            body = error.read()
            try:
                body = json.loads(body)
            except json.JSONDecodeError:
                body = body.decode(errors="replace")
            return error.code, body

    try:
        fixture = subprocess.Popen([binary, "fixture", "--directory", str(directory), "--https-port", str(fixture_port), "--failure-port", str(failure_port)], stdout=fixture_log, stderr=subprocess.STDOUT)
        for _ in range(100):
            fixture_log.flush()
            if (directory / "ca.der").exists() and "FIXTURE_READY" in (directory / "fixture.log").read_text():
                break
            if fixture.poll() is not None:
                raise AssertionError((directory / "fixture.log").read_text())
            time.sleep(0.05)
        else:
            raise AssertionError("Fixture startup timed out")
        config = json.loads(subprocess.check_output([binary, "print-config"]))
        config["api"].update(listen=f"127.0.0.1:{api_port}", token_env="SMARTHUB_TEST_TOKEN")
        config["storage"]["database"] = str(directory / "state.sqlite")
        config["audio"]["source"] = "synthetic"
        config["mqtt"]["enabled"] = False
        config["ca_certificate"] = str(directory / "ca.der")
        https = f"https://localhost:{fixture_port}"
        config["providers"] = [
            {"name": "failure", "endpoint": f"http://127.0.0.1:{failure_port}/v1/chat/completions", "model": "fixture", "key_env": None},
            {"name": "working", "endpoint": https + "/v1/chat/completions", "model": "fixture", "key_env": "SMARTHUB_FIXTURE_API_KEY"},
        ]
        config["tools"] = [{"name": "weather", "endpoint": https + "/mcp", "key_env": "SMARTHUB_FIXTURE_API_KEY"}]
        config["speech"].update(stt_endpoint=https + "/v1/audio/transcriptions", tts_endpoint=https + "/v1/audio/speech", key_env="SMARTHUB_FIXTURE_API_KEY")
        config_path = directory / "config.json"
        config_path.write_text(json.dumps(config))
        env = dict(os.environ, SMARTHUB_TEST_TOKEN=token, SMARTHUB_FIXTURE_API_KEY="local-fixture")

        def start_runtime():
            process = subprocess.Popen([binary, "serve", "--config", str(config_path)], env=env, stdout=runtime_log, stderr=subprocess.STDOUT)
            for _ in range(100):
                if process.poll() is not None:
                    raise AssertionError((directory / "runtime.log").read_text())
                try:
                    if request("/api/status")[0] == 200:
                        return process
                except (urllib.error.URLError, ConnectionError):
                    pass
                time.sleep(0.05)
            stop(process)
            raise AssertionError("Runtime startup timed out")

        runtime = start_runtime()
        assert b"SmartHub" in request("/", raw=True)[1]
        assert request("/api/status", auth=False)[0] == 401
        assert request("/api/text", {"text": ""})[0] == 400
        assert request("/api/text", {"text": "x" * 4097})[0] == 400
        assert request("/api/text", {"text": "включи свет"})[1]["handler"] == "local/device"
        assert request("/api/devices")[1][0]["on"] is True
        assert request("/api/text", {"text": "расскажи о хабе"})[1]["handler"] == "provider/working"
        assert request("/api/tools/call", {"name": "weather", "arguments": {}})[0] == 200
        assert request("/api/tools/call", {"name": "not-allowed", "arguments": {}})[0] == 400
        assert request("/api/text", {"text": "таймер 1 секунд"})[1]["handler"] == "local/timer"
        status = request("/api/config")[1]
        assert token not in json.dumps(status) and "local-fixture" not in json.dumps(status)
        routing = {key: status[key] for key in ("providers", "routes", "tools")}
        routing["routes"] = [{"contains": "срочно", "provider": "working"}]
        assert request("/api/config", routing, method="PUT")[0] == 200
        assert json.loads(config_path.read_text())["routes"] == routing["routes"]
        routing["routes"] = [{"contains": "wrong", "provider": "missing"}]
        assert request("/api/config", routing, method="PUT")[0] == 400
        with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
            responses = list(pool.map(lambda _: request("/api/text", {"text": "расскажи о хабе"})[0], range(24)))
        assert 200 in responses and set(responses) <= {200, 503}, responses
        wav = io.BytesIO()
        with wave.open(wav, "wb") as writer:
            writer.setnchannels(1)
            writer.setsampwidth(2)
            writer.setframerate(16000)
            writer.writeframes(b"\0\0" * 1600)
        assert request("/api/audio", wav.getvalue(), raw=True)[0] == 200
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            status = request("/api/status")[1]
            if status["metrics"]["tts_calls"] and status["audio"]["playback_bytes"] > 44 and status["metrics"]["timers_fired"]:
                break
            time.sleep(0.1)
        else:
            raise AssertionError(status)
        assert status["metrics"]["fallbacks"] > 0
        assert status["storage"]["history"] <= config["storage"]["history_rows"]
        assert request("/api/audio/last", raw=True)[1].startswith(b"RIFF")
        # Stop cleanly, then check that SQLite state survives a real process restart.
        assert request("/api/devices/demo-light", {"on": True}, method="PUT")[0] == 200
        stop(runtime)
        config["audio"]["source"] = "silence"
        config_path.write_text(json.dumps(config))
        runtime = start_runtime()
        assert request("/api/devices")[1][0]["on"] is True
        assert request("/api/history")[1]
        print("Native integration passed: authentication, bounds, devices, fallback HTTPS, MCP JSON, timers, PCM upload, STT/TTS adapters, backpressure, config and SQLite restart")
    except Exception:
        print("FIXTURE LOG:\n" + (directory / "fixture.log").read_text(errors="replace"))
        print("RUNTIME LOG:\n" + (directory / "runtime.log").read_text(errors="replace"))
        raise
    finally:
        stop(runtime)
        stop(fixture)
        fixture_log.close()
        runtime_log.close()
