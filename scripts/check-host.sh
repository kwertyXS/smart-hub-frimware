#!/usr/bin/env bash
set -u
missing=0
for tool in bash which sed make gcc g++ ar as ld nm objcopy objdump patch gzip bzip2 \
    perl tar cpio unzip rsync file bc find xargs awk wget curl sha256sum python3 xz; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        printf 'Отсутствует: %s\n' "$tool"
        missing=1
    fi
done
if (( missing )); then
    printf 'Установите недостающие инструменты или добавьте их в PATH.\n'
    exit 1
fi
printf 'Основные инструменты найдены. Зависимости пакетов дополнительно проверит Buildroot.\n'
printf 'Системный QEMU не обязателен: он включён в сборку как host-пакет.\n'
