#!/usr/bin/env bash
set -euo pipefail
project_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
version=2026.11
checksum=55ca95e9c864403ebd87e346110a68d8c079644e9922cd886872674e4797d616
cache_dir="$project_dir/.cache"
archive="$cache_dir/buildroot-$version.tar.xz"
source_dir="$cache_dir/buildroot-$version"
mkdir -p "$cache_dir"
if [[ ! -f "$archive" ]]; then
    temp_archive=$(mktemp "$cache_dir/buildroot-download.XXXXXX")
    trap 'rm -f -- "$temp_archive"' EXIT
    curl --fail --location --retry 3 --output "$temp_archive" \
        "https://buildroot.org/downloads/buildroot-$version.tar.xz"
    printf '%s  %s\n' "$checksum" "$temp_archive" | sha256sum --check --status
    mv -- "$temp_archive" "$archive"
    trap - EXIT
fi
printf '%s  %s\n' "$checksum" "$archive" | sha256sum --check --status
if [[ ! -f "$source_dir/Makefile" ]]; then
    tar -xJf "$archive" -C "$cache_dir"
fi
printf 'Buildroot %s: %s\n' "$version" "$source_dir"
