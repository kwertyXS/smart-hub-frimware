# Как создавать модули

Сейчас под модулем понимаем обычное Linux-приложение или библиотеку, включённую
в прошивку как **пакет Buildroot**. Будущая система плагинов AI Router ещё не
спроектирована. Драйверы и модули ядра Linux — отдельный механизм.

## Работающий пример: smarthub-demo

В репозитории есть учебное C++17-приложение с CMake. Оно включено в defconfig
и устанавливается как `/usr/bin/smarthub-demo`. Само при загрузке не запускается.
Выбор языка основного движка остаётся между C++ и Rust.

```text
apps/smarthub-demo/
  CMakeLists.txt                  Как собрать программу
  LICENSE                         Лицензия исходников пакета
  src/main.cpp                    Код CLI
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
Автоматически выполнить эту проверку в VM с сохранением лога: `make smoke`.

## Как связаны CMake и Buildroot

`CMakeLists.txt` описывает само приложение: исходники, библиотеки, стандарт
языка и установку бинарника. Он подходит и для сборки на ноутбуке.

Рецепт `smarthub-demo.mk` описывает место приложения в прошивке:

```make
SMARTHUB_DEMO_VERSION = 0.1.0
SMARTHUB_DEMO_SITE = $(BR2_EXTERNAL_SMARTHUB_PATH)/../apps/smarthub-demo
SMARTHUB_DEMO_SITE_METHOD = local
SMARTHUB_DEMO_LICENSE = MIT
SMARTHUB_DEMO_LICENSE_FILES = LICENSE

$(eval $(cmake-package))
```

`SITE_METHOD = local` берёт исходники из нашего репозитория. Buildroot
синхронизирует их в рабочий каталог `output/qemu-aarch64/build/smarthub-demo-custom/`.
`cmake-package` добавляет этапы настройки, сборки и установки. Он передаёт
CMake кросс-компилятор, sysroot и префикс установки `/usr`.
Поэтому `install(... DESTINATION bin)` помещает бинарник в `/usr/bin` будущего
образа. Компилятор на ARM-устройстве для этого не нужен.

## Изменить и пересобрать один модуль

Исходник редактируется в `apps/smarthub-demo/src/main.cpp`. После изменения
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

При изменении параметров настройки или зависимостей CMake:

```sh
make br TARGET=smarthub-demo-reconfigure
make build
```

Один `make build` не отслеживает произвольные изменения локальных исходников
уже собранного пакета. Для такого рабочего цикла нужен `*-rebuild`.

## Добавить новый C++-модуль

Например, для `smarthub-router`:

1. Создайте `apps/smarthub-router/` с кодом, `CMakeLists.txt` и лицензией.
   За основу можно взять `apps/smarthub-demo/`, переименовав проект и бинарник.
2. Создайте `buildroot-external/package/smarthub-router/Config.in`:

   ```kconfig
   config BR2_PACKAGE_SMARTHUB_ROUTER
       bool "smarthub-router"
       depends on BR2_INSTALL_LIBSTDCPP
       help
         SmartHub request router.
   ```

3. Создайте `smarthub-router.mk` рядом, заменив префикс переменных на
   `SMARTHUB_ROUTER` и путь на `apps/smarthub-router`. Если лицензия другая,
   укажите её вместо MIT.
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

Если модуль использует, например, библиотеку из другого пакета, рецепт
указывает её в `SMARTHUB_ROUTER_DEPENDENCIES`, а `Config.in` должен корректно
выбирать пакет библиотеки с учётом его ограничений. Одного `find_package`
в CMake недостаточно, чтобы Buildroot автоматически включил библиотеку.

## Быстрые проверки на ноутбуке

Для логики, которой не нужно ARM-оборудование, удобно собирать тот же код
нативно. Это быстрее запуска VM и подходит для обычной отладки в CLion:

```sh
cmake -S apps/smarthub-demo -B build/native-demo -DCMAKE_BUILD_TYPE=Debug
cmake --build build/native-demo
./build/native-demo/smarthub-demo --hello
```

Эта сборка создаёт x86_64-бинарник для текущего ноутбука. Версия, собранная
Buildroot, — AArch64-бинарник для VM. Проверка интеграции с образом проходит
в QEMU.

## Если модуль на Rust

Для Rust исходники приложения также находятся в `apps/<имя>/`, с `Cargo.toml`,
`Cargo.lock`, `src/` и лицензией. В рецепте используется `$(eval $(cargo-package))`
вместо `cmake-package`. Пункт `Config.in` должен зависеть от
`BR2_PACKAGE_HOST_RUSTC_TARGET_ARCH_SUPPORTS` и выбирать
`BR2_PACKAGE_HOST_RUSTC`, как в руководстве Buildroot. Текущая цель с glibc —
`aarch64-unknown-linux-gnu`.

`Cargo.lock` хранится в Git. Buildroot обеспечивает кросс-компиляцию и установку
бинарника. Для внешних зависимостей Cargo нужно также обеспечить vendoring:
при обычной загрузке исходников Buildroot выполняет его автоматически,
а для локальных/override-исходников подготовку зависимостей требуется настроить
отдельно. Сборка Cargo-пакетов в Buildroot использует `--offline --locked`.

Пример Rust-пакета в текущий каркас ещё не включён. Рабочий учебный пример
здесь — C++; добавление Rust не требует менять ОС или переходить на другую VM.

## Если модуль должен запускаться при загрузке

Долгоживущий процесс оформляется как сервис. Сейчас используется BusyBox init:
стартовые скрипты находятся в `/etc/init.d/` и имеют имена вида `S50smarthub`.
Рецепт пакета может установить такой скрипт через hook `*_INSTALL_INIT_SYSV`.
Сервису нужны корректные запуск, остановка, управление PID, настройки и логи.
Для короткого учебного CLI автозапуск не нужен.

При запуске модуля вручную внутри VM его ресурсы можно смотреть командами
`ps`, `free -m`, `smarthub-resources` и в `/proc/<PID>/status`.

Источники: [свои пакеты Buildroot](https://buildroot.org/downloads/manual/manual.html#adding-packages),
[CMake-пакеты](https://buildroot.org/downloads/manual/manual.html#_infrastructure_for_cmake_based_packages),
[Cargo-пакеты](https://buildroot.org/downloads/manual/manual.html#_infrastructure_for_cargo_based_packages),
[работа с локальными исходниками](https://buildroot.org/downloads/manual/manual.html#_using_buildroot_during_development).
