#!/usr/bin/env python3
"""Create a writable local development config once, preserving later user edits."""
import json
from pathlib import Path
import subprocess

project = Path(__file__).resolve().parent.parent
directory = project / "output/native-runtime"
directory.mkdir(parents=True, exist_ok=True)
path = directory / "config.json"
if not path.exists():
    config = json.loads(subprocess.check_output([str(project / "apps/smarthub-runtime/target/debug/smarthub-runtime"), "print-config"]))
    config["storage"]["database"] = str(directory / "state.sqlite")
    config["mqtt"]["enabled"] = False
    path.write_text(json.dumps(config, ensure_ascii=False, indent=2))
print(f"Native configuration: {path}\nWeb UI: http://127.0.0.1:8080/")
