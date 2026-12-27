#!/usr/bin/env python3
"""Run isolated QEMU resource scenarios; keep raw artifacts outside Git."""
import argparse
import datetime
import json
from pathlib import Path
import re
import subprocess
import sys

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--output", type=Path, default=Path("output/qemu-aarch64"))
parser.add_argument("--seconds", type=int, default=10)
args = parser.parse_args()
project = Path(__file__).resolve().parent.parent
reports = project / "reports"
reports.mkdir(exist_ok=True)
cases = [(64, 0), (64, 16), (64, 32), (128, 0), (128, 16), (128, 32), (256, 0), (256, 32)]
rows = []
for ram, reserve in cases:
    before = set(reports.glob("qemu-*.log"))
    print(f"Measuring VM={ram} MiB, synthetic model reserve={reserve} MiB", flush=True)
    command = [sys.executable, str(project / "scripts/measure-qemu.py"), "--output", str(args.output.resolve()),
               "--ram", str(ram), "--runtime-benchmark", "--reserve-mib", str(reserve),
               "--seconds", str(args.seconds), "--timeout", "120"]
    result = subprocess.run(command, cwd=project, capture_output=True, text=True, timeout=150)
    new_logs = sorted(set(reports.glob("qemu-*.log")) - before)
    if not new_logs:
        raise SystemExit(result.stdout + result.stderr)
    log_path = new_logs[-1]
    console = log_path.read_text(errors="replace")
    report_path = log_path.with_suffix(".json")
    data = json.loads(report_path.read_text()) if report_path.exists() else {}
    hashes = dict(re.findall(r"SHA256 ([^:]+): ([0-9a-f]{64})", console))
    row = {"ram_mib": ram, "synthetic_model_reserve_mib": reserve,
           "passed": result.returncode == 0 and data.get("passed", False),
           "oom": bool(re.search(r"Out of memory|oom-kill|Killed process", console)),
           "runtime_peak_sampled_rss_kib": data.get("runtime_peak_sampled_rss_kib"),
           "runtime_hwm_kib": data.get("final_status", {}).get("process", {}).get("hwm_kib"),
           "runtime_pss_kib": data.get("final_status", {}).get("process", {}).get("pss_kib"),
           "system_min_available_kib": data.get("system_min_available_kib"),
           "idle_process": data.get("idle_status", {}).get("process", {}),
           "ok_requests": data.get("ok"), "backpressure": data.get("backpressure"), "errors": data.get("errors"),
           "metrics": data.get("final_status", {}).get("metrics", {}),
           "artifacts": hashes, "log": str(log_path), "report": str(report_path) if report_path.exists() else None}
    rows.append(row)
    print(json.dumps({key: value for key, value in row.items() if key not in ("metrics", "artifacts")}), flush=True)
stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%SZ")
summary = {"created_utc": stamp, "duration_seconds": args.seconds, "cases": rows,
           "scope": "Actual runtime plus MQTT broker, loopback HTTPS/STT/TTS/MCP fixtures and load generator. Model reserves are touched anonymous memory, not inference."}
path = reports / f"runtime-matrix-{stamp}.json"
path.write_text(json.dumps(summary, ensure_ascii=False, indent=2))
print(f"Matrix summary: {path}")
if any(not row["passed"] for row in rows if row["ram_mib"] >= 128):
    raise SystemExit("One or more 128/256 MiB workloads failed; inspect the reports")
