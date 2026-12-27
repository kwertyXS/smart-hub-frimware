#!/usr/bin/env python3
"""Boot the development VM, collect guest memory data, and power it off."""
import argparse
import datetime
import hashlib
import json
import pathlib
import re
import selectors
import subprocess
import time

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--output", type=pathlib.Path, required=True)
parser.add_argument("--ram", type=int, default=128)
parser.add_argument("--timeout", type=int, default=240)
parser.add_argument("--check-demo", action="store_true", help="Also verify the demo CLI inside the VM")
parser.add_argument("--runtime-benchmark", action="store_true", help="Run the complete runtime workload")
parser.add_argument("--reserve-mib", type=int, default=0, help="Touched synthetic model reservation, not neural inference")
parser.add_argument("--seconds", type=int, default=10)
args = parser.parse_args()
if args.ram <= 0 or args.timeout <= 0:
    parser.error("RAM and timeout must be positive")
if not 0 <= args.reserve_mib <= 48 or not 3 <= args.seconds <= 120:
    parser.error("Reserve must be 0..48 MiB and duration 3..120 seconds")
if args.check_demo and args.runtime_benchmark:
    parser.error("Choose either demo smoke or runtime benchmark")

project = pathlib.Path(__file__).resolve().parent.parent
reports = project / "reports"
reports.mkdir(exist_ok=True)
stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%S.%fZ")
log_path = reports / f"qemu-{args.ram}MiB-{stamp}.log"
command = ["bash", str(project / "scripts/run-qemu.sh"), str(args.output.resolve()), str(args.ram)]
buffer = b""
stage = "login"
complete = False
deadline = time.monotonic() + args.timeout

with log_path.open("wb") as log:
    log.write(f"VM RAM: {args.ram} MiB; CPU: cortex-a53; vCPU: 1\n".encode())
    log.write(f"Demo CLI smoke check: {args.check_demo}\n".encode())
    log.write(f"Runtime benchmark: {args.runtime_benchmark}; synthetic model reservation: {args.reserve_mib} MiB\n".encode())
    for relative in (".config", "images/Image", "images/rootfs.ext4"):
        artifact = args.output / relative
        if artifact.is_file():
            digest = hashlib.sha256()
            with artifact.open("rb") as source:
                for block in iter(lambda: source.read(1024 * 1024), b""):
                    digest.update(block)
            log.write(f"SHA256 {relative}: {digest.hexdigest()}\n".encode())
    if (args.output / ".config").is_file():
        log_path.with_suffix(".config").write_bytes((args.output / ".config").read_bytes())
    with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, bufsize=0) as vm:
        try:
            with selectors.DefaultSelector() as selector:
                selector.register(vm.stdout, selectors.EVENT_READ)
                eof = False
                while time.monotonic() < deadline:
                    events = selector.select(timeout=1)
                    if not events and vm.poll() is not None:
                        break
                    for key, _ in events:
                        chunk = key.fileobj.read(65536)
                        if not chunk:
                            eof = True
                            break
                        log.write(chunk)
                        log.flush()
                        buffer = (buffer + chunk)[-131072:]
                        if b"Kernel panic - not syncing" in buffer:
                            raise SystemExit(f"Guest kernel panic. Console log: {log_path}")
                        if stage == "login" and b"login:" in buffer:
                            vm.stdin.write(b"root\n")
                            stage = "shell"
                            buffer = b""
                        elif stage == "shell" and b"# " in buffer:
                            if args.runtime_benchmark:
                                vm.stdin.write(
                                    (f"sleep 2; smarthub-bench {args.reserve_mib} {args.seconds}; "
                                     "runtime_status=$?; smarthub-resources; "
                                     "printf '\\nSMARTHUB_RUNTIME_STATUS=%s\\n' \"$runtime_status\"; poweroff\n").encode()
                                )
                            elif args.check_demo:
                                vm.stdin.write(
                                    b"sleep 3; smarthub-demo --version && smarthub-demo --hello; "
                                    b"demo_status=$?; smarthub-resources; "
                                    b"printf '\\nSMARTHUB_DEMO_STATUS=%s\\n' \"$demo_status\"; poweroff\n"
                                )
                            else:
                                vm.stdin.write(b"sleep 3; smarthub-resources; poweroff\n")
                            stage = "report"
                            buffer = b""
                        elif stage == "report" and b"SMARTHUB_RESOURCES_END" in buffer:
                            complete = True
                    if eof or (complete and vm.poll() is not None):
                        break
            if not complete:
                raise SystemExit(f"Resource report did not complete. Console log: {log_path}")
            if args.check_demo:
                demo_ok = (
                    re.search(rb"[\r\n]SMARTHUB_DEMO_STATUS=0[\r\n]", buffer)
                    and re.search(rb"[\r\n]smarthub-demo [0-9]+\.[0-9]+\.[0-9]+[\r\n]", buffer)
                    and b"Hello from SmartHub!" in buffer
                )
                if not demo_ok:
                    raise SystemExit(f"Demo CLI check failed. Console log: {log_path}")
                print("Demo CLI check passed inside the AArch64 VM.")
            if args.runtime_benchmark:
                log.flush()
                console = log_path.read_text(errors="replace").replace("\r", "")
                match = re.search(r"\nRUNTIME_BENCHMARK_BEGIN\n(.+?)\nRUNTIME_BENCHMARK_END", console, re.S)
                report = json.loads(match.group(1)) if match else {}
                idle = re.search(r"\nRUNTIME_IDLE_BEGIN\n(.+?)\nRUNTIME_IDLE_END", console, re.S)
                idle_status = {}
                if idle:
                    try:
                        chunk = idle.group(1)
                        idle_status = json.JSONDecoder().raw_decode(chunk[chunk.index("{"):])[0]
                    except (ValueError, json.JSONDecodeError):
                        pass
                passed = bool(re.search(r"\nSMARTHUB_RUNTIME_STATUS=0\n", console)) and bool(report)
                report.update(vm_ram_mib=args.ram, reserve_mib=args.reserve_mib, idle_status=idle_status, passed=passed, console_log=str(log_path), oom=bool(re.search(r"Out of memory|oom-kill|Killed process", console)))
                result_path = log_path.with_suffix(".json")
                result_path.write_text(json.dumps(report, ensure_ascii=False, indent=2))
                print(f"Runtime report: {result_path}")
                if not passed:
                    raise SystemExit(f"Runtime workload failed. Console log: {log_path}")
            print(f"Resource report: {log_path}")
        finally:
            if vm.poll() is None:
                vm.terminate()
                try:
                    vm.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    vm.kill()
                    vm.wait()
