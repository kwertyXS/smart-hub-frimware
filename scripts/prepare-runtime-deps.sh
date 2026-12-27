#!/usr/bin/env bash
set -euo pipefail
project_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
cargo_bin=${1:-cargo}
manifest="$project_dir/apps/smarthub-runtime/Cargo.toml"
lock_hash=$(sha256sum "$project_dir/apps/smarthub-runtime/Cargo.lock" | cut -d ' ' -f1)
vendor_root="$project_dir/dl/smarthub-runtime-vendor"
vendor_dir="$vendor_root/$lock_hash"
if [[ -f "$vendor_dir/.smarthub-lock.sha256" ]] && [[ $(cat "$vendor_dir/.smarthub-lock.sha256") == "$lock_hash" ]]; then
    printf 'Rust runtime dependencies already prepared.\n'
    exit 0
fi
mkdir -p "$project_dir/dl/smarthub-cargo-home" "$vendor_root"
temporary=$(mktemp -d "$vendor_root/.prepare.XXXXXX")
trap 'rm -rf -- "$temporary"' EXIT
CARGO_HOME="$project_dir/dl/smarthub-cargo-home" "$cargo_bin" vendor --manifest-path "$manifest" --locked "$temporary/vendor" > "$temporary/config.toml"
printf '%s\n' "$lock_hash" > "$temporary/vendor/.smarthub-lock.sha256"
mv -- "$temporary/vendor" "$vendor_dir"
printf 'Prepared pinned dependencies in %s\n' "$vendor_dir"
