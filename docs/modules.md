# Как создавать Rust-модули

Собственные приложения SmartHub пишутся на Rust. Сейчас под модулем понимаем
обычное Linux-приложение или библиотеку, включённую в прошивку как **пакет
Buildroot**. Будущая система плагинов AI Router ещё не спроектирована.
Драйверы и модули ядра Linux — отдельный механизм. Сторонние C/C++-библиотеки
можно подключать при необходимости.

## Работающий пример: smarthub-demo

В репозитории есть учебное Rust-приложение без внешних зависимостей. Оно
включено в defconfig и устанавливается как `/usr/bin/smarthub-demo`.
Само при загрузке не запускается. Это пример сборки и запуска, голосовой
движок и AI Router ещё не реализованы.

```text
apps/smarthub-demo/
  Cargo.toml                      Имя, версия и параметры приложения
  Cargo.lock                      Зафиксированные версии зависимостей
  LICENSE                         Лицензия исходников пакета
  src/main.rs                     Код CLI
buildroot-external/package/smarthub-demo/
  Config.in                       Переключатель пакета в menuconfig
  smarthub-demo.mk                 Рецепт интеграции с Buildroot
```

После сборки и входа в VM:

```sh
smarthub-demo --help
smarthub-demo --version
smarthub-demo --hello
```

Ожидаемый ответ последней команды: `Hello from SmartHub!`.
Автоматическая проверка в VM с сохранением лога: `make smoke`.

## Как связаны Cargo и Buildroot

`Cargo.toml` описывает приложение: имя, версию, редакцию Rust и зависимости.
Исходник `src/main.rs` — точка входа исполняемой программы. Cargo умеет собрать
этот же код для ноутбука и для целевой архитектуры.

Рецепт `smarthub-demo.mk` описывает место приложения в прошивке:

```make
SMARTHUB_DEMO_VERSION = 0.1.0
SMARTHUB_DEMO_SITE = $(BR2_EXTERNAL_SMARTHUB_PATH)/../apps/smarthub-demo
SMARTHUB_DEMO_SITE_METHOD = local
SMARTHUB_DEMO_OVERRIDE_SRCDIR_RSYNC_EXCLUSIONS = --exclude target/
SMARTHUB_DEMO_LICENSE = MIT
SMARTHUB_DEMO_LICENSE_FILES = LICENSE

$(eval $(cargo-package))
```

`SITE_METHOD = local` берёт исходники из нашего репозитория. Buildroot
синхронизирует их в рабочий каталог `output/qemu-aarch64/build/smarthub-demo-0.1.0/`.
Локальный Cargo-кэш `target/` исключён из этой синхронизации, чтобы нативная
сборка на ноутбуке не копировалась в рабочее дерево ARM-пакета.
`cargo-package` добавляет этапы сборки и установки. Buildroot предоставляет
компилятор Rust, стандартную библиотеку для ARM64, C-linker и sysroot.
Текущая цель — `aarch64-unknown-linux-gnu`. Бинарник устанавливается в
`/usr/bin` будущего образа. Rust и Cargo внутри VM для запуска не нужны.

Пункт `Config.in` содержит требования к поддержке архитектуры и включает
компилятор хоста:

```kconfig
config BR2_PACKAGE_SMARTHUB_DEMO
    bool "smarthub-demo"
    depends on BR2_PACKAGE_HOST_RUSTC_TARGET_ARCH_SUPPORTS
    select BR2_PACKAGE_HOST_RUSTC
```

Buildroot использует собственную закреплённую версию Rust. Версия `rustc`,
установленная на ноутбуке, используется для нативной разработки. Поле
`rust-version` в Cargo.toml задаёт минимальную поддерживаемую версию языка,
а не устанавливает конкретный toolchain.

## Изменить и пересобрать один модуль

Исходник редактируется в `apps/smarthub-demo/src/main.rs`. После изменения
на ноутбуке:

```sh
make br TARGET=smarthub-demo-rebuild
make build
make run
```

Первая команда синхронизирует код, пересобирает и устанавливает пакет в
промежуточное дерево системы. Вторая упаковывает обновлённый образ. Третья
запускает его. Уже работающая VM продолжает использовать прежний образ;
для проверки новой версии завершите её через `poweroff` и запустите снова.

Один `make build` не отслеживает произвольные изменения локальных исходников
уже собранного пакета. Для такого рабочего цикла нужен `*-rebuild`.
`*-reconfigure` также доступен, если нужно перезапустить этап настройки пакета.

## Быстрые проверки на ноутбуке

Для логики, которой не нужно ARM-оборудование, удобно собирать тот же код
нативно. Из корня репозитория:

```sh
cargo run --manifest-path apps/smarthub-demo/Cargo.toml --offline --locked -- --hello
cargo build --manifest-path apps/smarthub-demo/Cargo.toml --offline --locked
cargo fmt --manifest-path apps/smarthub-demo/Cargo.toml -- --check
```

Эта сборка создаёт x86_64-бинарник для текущего ноутбука в
`apps/smarthub-demo/target/`. Версия, собранная Buildroot, — AArch64-бинарник
для VM. Проверка интеграции с образом проходит через `make smoke` в QEMU.
Каталоги `target/` исключены из Git, Cargo.toml и Cargo.lock хранятся в Git.

В CLion с Rust-плагином или RustRover можно открыть
`apps/smarthub-demo/Cargo.toml` и запускать те же Cargo-команды из IDE.

## Добавить новый Rust-модуль

Например, для `smarthub-router`:

1. Создайте Cargo-проект без вложенного Git-репозитория:

   ```sh
   cargo new --bin --vcs none apps/smarthub-router
   cp LICENSE apps/smarthub-router/LICENSE
   cargo generate-lockfile --manifest-path apps/smarthub-router/Cargo.toml --offline
   ```

   В Cargo.toml задайте `license = "MIT"` и `publish = false`, если модуль
   использует лицензию проекта и не предназначен для публикации на crates.io.
   Если лицензия другая, укажите её и соответствующий файл.

2. Создайте `buildroot-external/package/smarthub-router/Config.in`:

   ```kconfig
   config BR2_PACKAGE_SMARTHUB_ROUTER
       bool "smarthub-router"
       depends on BR2_PACKAGE_HOST_RUSTC_TARGET_ARCH_SUPPORTS
       select BR2_PACKAGE_HOST_RUSTC
       help
         SmartHub request router.
   ```

3. Создайте `smarthub-router.mk` рядом, заменив префикс переменных примера на
   `SMARTHUB_ROUTER` и путь на `apps/smarthub-router`. Укажите версию и лицензию
   своего приложения.
4. Добавьте в меню `buildroot-external/Config.in` строку:

   ```kconfig
   source "$BR2_EXTERNAL_SMARTHUB_PATH/package/smarthub-router/Config.in"
   ```

5. Откройте `make menuconfig`, выберите пакет в
   `External options → SmartHub packages`, затем:

   ```sh
   make savedefconfig
   make build
   make run
   ```

Рецепты `.mk` подхватываются автоматически через `external.mk`. Пункт меню
`Config.in` подключается явно. Имена с дефисом в переменных становятся
именами с подчёркиванием: `smarthub-router` → `SMARTHUB_ROUTER`.

## Внешние зависимости

Для рабочего `smarthub-runtime` подготовка уже автоматизирована:
`make runtime-deps` сохраняет vendored-зависимости в `dl/` по хешу Cargo.lock.
`make build` и `make br TARGET=smarthub-runtime-rebuild` вызывают её автоматически.
Рецепт создаёт Cargo source override в рабочем каталоге Buildroot, поэтому
сама компиляция использует `--offline --locked`. Кэши остаются вне Git.
Нативная сборка использует `CARGO_HOME=$PWD/dl/smarthub-cargo-home`.
Рабочий цикл и тесты описаны в [runtime](runtime.md).

Cargo.lock хранит точные версии зависимостей. Buildroot собирает Cargo-пакеты
с `--offline --locked`: к этому моменту исходники зависимостей уже должны быть
доступны. У `smarthub-demo` внешних зависимостей нет, поэтому дополнительная
подготовка для него не нужна.

Для других локальных/override-исходников автоматический этап загрузки и vendoring
Buildroot пропускается. После добавления crate требуется отдельно подготовить
его зависимости. Один вариант — выполнить из каталога приложения
`cargo vendor --locked vendor` и добавить выведенные секции `[source.*]` в
его `.cargo/config.toml`, сохранив другие настройки, если они уже есть.
Относительный путь `vendor` должен соответствовать расположению приложения.
Для сборки после клонирования vendored-исходники также должны быть доступны
через Git или явно описанный этап подготовки.

Для пакета с загрузкой исходников из release-архива Buildroot умеет выполнять
vendoring сам; тогда нужны закреплённые версии и корректные хеши архива.

Если crate использует системную C/C++-библиотеку, соответствующий пакет
указывается в `*_DEPENDENCIES`, а его выбор и ограничения — в Config.in.
Cargo-зависимость сама по себе не включает системную библиотеку в Buildroot.

## Если модуль должен запускаться при загрузке

Долгоживущий процесс оформляется как сервис. Сейчас используется BusyBox init:
стартовые скрипты находятся в `/etc/init.d/` и имеют имена вида `S50smarthub`.
Рецепт пакета может установить такой скрипт через hook `*_INSTALL_INIT_SYSV`.
Сервису нужны корректные запуск, остановка, управление PID, настройки и логи.
Для короткого учебного CLI автозапуск не нужен.

При запуске модуля вручную внутри VM его ресурсы можно смотреть командами
`ps`, `free -m`, `smarthub-resources` и в `/proc/<PID>/status`.

Источники: [Cargo-пакеты Buildroot](https://buildroot.org/downloads/manual/manual.html#_infrastructure_for_cargo_based_packages),
[локальные исходники](https://buildroot.org/downloads/manual/manual.html#_using_buildroot_during_development),
[Cargo.toml](https://doc.rust-lang.org/cargo/reference/manifest.html),
[cargo vendor](https://doc.rust-lang.org/cargo/commands/cargo-vendor.html).
