SHELL := /bin/bash
.DEFAULT_GOAL := help

BUILDROOT_DIR := $(CURDIR)/.cache/buildroot-2026.11
OUTPUT_DIR ?= $(CURDIR)/output/qemu-aarch64
override OUTPUT_DIR := $(abspath $(OUTPUT_DIR))
JOBS ?= 8
RAM_MB ?= 128
export PATH := $(CURDIR)/.cache/host-tools/usr/bin:$(PATH)
BR_MAKE = $(MAKE) -C "$(BUILDROOT_DIR)" O="$(OUTPUT_DIR)" BR2_EXTERNAL="$(CURDIR)/buildroot-external" BR2_DL_DIR="$(CURDIR)/dl"

.PHONY: help doctor prepare configure ensure-config build br menuconfig savedefconfig run measure smoke
help:
	@printf '%s\n' 'make doctor         Проверить инструменты хоста' 'make prepare        Скачать и проверить Buildroot 2026.11' 'make configure      Применить начальный defconfig (сбросит текущие настройки)' 'make build          Собрать образ и QEMU; JOBS=8 по умолчанию' 'make br TARGET=...  Выполнить цель Buildroot, например smarthub-demo-rebuild' 'make menuconfig     Открыть настройки Buildroot' 'make savedefconfig  Сохранить настройки в buildroot-external/configs/' 'make run            Запустить VM; RAM_MB=128 по умолчанию' 'make measure        Загрузить VM и сохранить отчёт о памяти в reports/' 'make smoke          Проверить запуск smarthub-demo внутри VM'

doctor:
	@bash scripts/check-host.sh

prepare:
	@bash scripts/prepare-buildroot.sh

configure: prepare
	$(BR_MAKE) smarthub_qemu_aarch64_defconfig

ensure-config: prepare
	@if [ ! -f "$(OUTPUT_DIR)/.config" ]; then $(BR_MAKE) smarthub_qemu_aarch64_defconfig; fi

build: ensure-config
	@bash scripts/check-host.sh
	$(BR_MAKE) -j$(JOBS)

br: ensure-config
	@if [ -z "$(strip $(TARGET))" ]; then printf 'Укажите цель: make br TARGET=smarthub-demo-rebuild\n' >&2; exit 2; fi
	$(BR_MAKE) $(TARGET)

menuconfig: ensure-config
	$(BR_MAKE) menuconfig

savedefconfig: ensure-config
	$(BR_MAKE) savedefconfig

run:
	@bash scripts/run-qemu.sh "$(OUTPUT_DIR)" "$(RAM_MB)"

measure:
	@python3 scripts/measure-qemu.py --output "$(OUTPUT_DIR)" --ram "$(RAM_MB)"

smoke:
	@python3 scripts/measure-qemu.py --output "$(OUTPUT_DIR)" --ram "$(RAM_MB)" --check-demo
