#!/usr/bin/env bash
set -euo pipefail
output_dir=${1:?Specify the Buildroot output directory}
ram_mb=${2:-128}
if [[ ! "$ram_mb" =~ ^[1-9][0-9]*$ ]]; then
    printf 'RAM_MB должен быть положительным целым числом.\n' >&2
    exit 1
fi
qemu="$output_dir/host/bin/qemu-system-aarch64"
if [[ ! -x "$qemu" ]]; then
    qemu=$(command -v qemu-system-aarch64 || true)
fi
if [[ -z "$qemu" || ! -f "$output_dir/images/Image" || ! -f "$output_dir/images/rootfs.ext4" ]]; then
    printf 'Нужны QEMU AArch64, Image и rootfs.ext4. Сначала выполните make build.\n' >&2
    exit 1
fi
mkdir -p "$output_dir/tmp"
export TMPDIR
TMPDIR=$(cd -- "$output_dir/tmp" && pwd)
exec "$qemu" -machine virt -cpu cortex-a53 -accel tcg -smp 1 -m "$ram_mb" \
    -nographic -no-reboot -snapshot \
    -kernel "$output_dir/images/Image" \
    -append 'rootwait root=/dev/vda console=ttyAMA0' \
    -netdev user,id=eth0,restrict=on -device virtio-net-device,netdev=eth0 \
    -drive "file=$output_dir/images/rootfs.ext4,if=none,format=raw,id=hd0" \
    -device virtio-blk-device,drive=hd0
