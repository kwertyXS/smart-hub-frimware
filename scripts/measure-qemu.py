#!/usr/bin/env python3
"""Boot the development VM, collect guest memory data, and power it off."""
import argparse
import datetime
import hashlib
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
args = parser.parse_args()
if args.ram <= 0 or args.timeout <= 0:
    parser.error("RAM and timeout must be positive")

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
                            if args.check_demo:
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
            print(f"Resource report: {log_path}")
        finally:
            if vm.poll() is None:
                vm.terminate()
                try:
                    vm.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    vm.kill()
                    vm.wait()
