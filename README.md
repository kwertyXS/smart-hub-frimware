# Smart Hub Firmware

Прошивка умной колонки с ИИ и функциями хаба на базе Buildroot.

Сейчас готов ресурсный прототип AArch64 Linux в QEMU: Rust-сервис с API и
веб-панелью, AI Router с fallback, SQLite, локальные команды и таймеры, MQTT,
PCM/VAD и сетевые STT/TTS-адаптеры. Он запускается автоматически в образе.
Нейромодель слова активации, AEC и физическое аудиооборудование ещё не подключены.
Основной язык собственных приложений — Rust; сборка модулей выполняется Cargo.

## Быстрый запуск

Команды выполняются на Linux из корня проекта:

```sh
make doctor
make build
make run
```

Автоматическая проверка учебного модуля: `make smoke`.
Полная нагрузка хаба: `make benchmark RAM_MB=128 RESERVE_MIB=0`.

При первом `make build` автоматически скачивается Buildroot 2026.11,
применяется конфигурация и собирается система вместе с QEMU для ноутбука.
В консоли VM войдите как `root`, пароль не нужен:

```sh
smarthub-runtime ctl status
smarthub-runtime ctl text 'включи свет'
smarthub-runtime ctl text 'таймер 10 секунд'
smarthub-resources
poweroff
```

По умолчанию VM получает 128 МиБ RAM. Другой объём: `make run RAM_MB=64`.
Выход из QEMU: Ctrl+A, затем x. Изменения диска VM временные.

Веб-панель на ноутбуке: `make runtime-native`, затем `http://127.0.0.1:8080/`.
Нативные тесты: `make runtime-test`. Матрица памяти: `make benchmark-matrix`.

## Как устроен проект

```text
apps/                         Исходники наших приложений
buildroot-external/            Настройки прошивки и рецепты пакетов
  configs/                    Сохранённая конфигурация сборки
  package/                    Как собирать и устанавливать приложения
  board/qemu/rootfs-overlay/   Файлы, добавляемые в Linux-образ
  patches/                    Патчи зависимостей
scripts/                      Загрузка Buildroot, запуск VM, измерения
docs/                         Инструкции и результаты измерений
Makefile                      Команды разработки
PROJECT.md                    Решения и открытые вопросы
```

Каталоги `.cache/`, `dl/`, `output/`, `build/` и `reports/` создаются локально
и исключены из Git. В репозитории хранятся исходники, рецепты и документация.

## Документация

- [Как всё работает: сборка, структура, консоль VM, настройки](docs/development.md)
- [Ресурсный прототип: возможности, API, конфигурация и тесты](docs/runtime.md)
- [Измеренное потребление рабочего прототипа](docs/runtime-resources.md)
- [Как создавать Rust-модули: Cargo, пакеты Buildroot и пересборка](docs/modules.md)
- [Базовые измерения RAM и хранилища](docs/resource-baseline.md)
- [Концепция и решения проекта](PROJECT.md)

Список команд: `make help`.
