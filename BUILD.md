# BUILD.md — сборка Rustgram

Версия: 1.3.0-b1 · Разработчики: @gotovoid, @gexego

## Ровно два первичных входа

| Скрипт | Где запускается | Что делает |
| --- | --- | --- |
| `./build-linux.sh` | Linux-хост | полный цикл: проверки среды → AutoFix → fmt → clippy → check → test → debug+release → (опция `--ios`) кросс-сборка iOS → отчёт в `logs/` |
| `./build-ios.sh` | **на iPhone** (RootHide) | детект устройства/iOS/RootHide → RAM/диск → авто-параллелизм → AutoFix → check/test/build возможного → отчёт в `logs/` |

Дополнительные скрипты в `scripts/` вызываются первичными входами автоматически
и вручную по отдельности не нужны:

- `scripts/build-macos.sh` — подготовка Xcode-проекта на macOS (XcodeGen + TDLib).
- `scripts/build-ios-linux.sh` — iOS-сборка на Linux через kxbuild (вызывается `./build-linux.sh --ios`).
- `scripts/build-ios-dependencies.sh` — статиклиб ядра + UniFFI-биндинги (фаза Xcode).
- `scripts/build-tdlib-ios.sh` / `build-tdlib-ios-linux.sh` — TDLib → статический XCFramework.
- `scripts/package-ipa.sh`, `merge-static-libs.py` — упаковка.

## Офлайн-сборка: что уже лежит в архиве

Архив самодостаточен: после распаковки **скачивать ничего не нужно** —
ни крейты, ни TDLib, ни OpenSSL, ни gperf, ни XcodeGen-проект.

| В вендоре | Что это | Зачем |
| --- | --- | --- |
| `vendor/crates/` (103 МБ) | все крейты crates.io по `Cargo.lock` | `cargo` берёт их через `.cargo/config.toml` (source replacement), сеть не нужна |
| `vendor/td/` | полный исходник TDLib 1.8.71 **с уже сгенерированными TL-исходниками** (`td/generate/auto/…`) | кросс-сборка XCFramework без git clone; генерация уже выполнена, поэтому **gperf на машине не нужен** |
| `vendor/tools/gperf-3.1.tar.gz` | исходник gperf 3.1 | запасной путь: если TL-исходники кто-то удалит, скрипт соберёт gperf локально, без ftp.gnu.org |
| `vendor/tools/openssl-3.5.7.tar.gz` (51 МБ) | исходник OpenSSL | iOS-сборка OpenSSL без github.com |
| `ios/Rustgram.xcodeproj/` | готовый проект, синхронный с `project.yml` (включая `PluginView.swift` и версию 1.3.0-b1) | kxbuild/Xcode работают без XcodeGen; если XcodeGen есть — проект перегенерируется из `project.yml` |
| `ios/Rustgram/Generated/` | свежие UniFFI-биндинги (плагины, настройки, темы, ws-proxy) | не нужен `--features bindgen` для первой сборки |

Сеть может понадобиться только один раз и только для инструментов самой
машины (не для исходников): установка Rust-тулчейна (`rustup`, компонент
`rustfmt`, стандартная библиотека `rustup target add aarch64-apple-ios`),
`cmake` (pacman/brew/pip), `kxbuild` + iOS SDK. Всё, что скрипты ранее
качали сами (gperf, OpenSSL, XcodeGen-репозиторий, td-репозиторий, крейты),
теперь берётся из архива; скачивание осталось только как запасной путь,
если локального файла нет.

## Linux

```bash
./build-linux.sh              # полный цикл
./build-linux.sh --fast       # без тестов и debug
./build-linux.sh --ios        # + кросс-сборка iOS (нужен kxbuild + iOS SDK)
./build-linux.sh --clean      # очистить кеш перед сборкой
```

Требования: rustup (rustc 1.85+/edition 2024), cc/clang. Для `--ios` дополнительно:
`kxbuild` (https://www.kxbuild.net) и iPhoneOS SDK; doctor запускается вручную
один раз (скрипт его не дёргает — прежний `doctor || true` удалён как опасный).

Выход: `target/release/tg-ws-proxy`, `target/release/rustgram-autofix`,
`target/release/librustgram_core.a/.so`, `logs/build-linux-report.md`.

## iPhone (RootHide)

```bash
# в терминале на устройстве (NewTerm 2 / ssh), в каталоге проекта:
./build-ios.sh                       # полный доступный цикл
./build-ios.sh --profile check       # только проверка компиляции
./build-ios.sh --profile test        # + тесты (нужно ≥3.5 ГБ RAM)
./build-ios.sh --profile release     # release-сборка
./build-ios.sh --jobs 1              # принудительный параллелизм
```

Скрипт сам: определяет архитектуру/iOS/наличие `/var/jb` (RootHide), RAM и
свободное место, выбирает `CARGO_BUILD_JOBS` (1–2), отключает debug-инфо при
малой памяти, ставит trap на прерывание с подсказкой при OOM (код 137 →
`--jobs 1 --profile check`). Если Rust-тулчейна на устройстве нет — выполняются
все проверки окружения и точно сообщается, чего не хватает. Хост устройства
равен цели `aarch64-apple-ios`, поэтому при наличии тулчейна `tg-ws-proxy`
можно запускать прямо на iPhone.

Честные пределы: arm64e — UNSUPPORTED; сборка встраиваемого .ipa на самом
устройстве не настроена (для .ipa используйте Linux/macOS-пути).

## macOS

```bash
brew install xcodegen
bash scripts/build-macos.sh --open   # TDLib → XCFramework, биндинги, .xcodeproj, открыть Xcode
```

## Установка на iPhone

- **TrollStore** (iOS 14.0–16.6.1, 17.0): unsigned IPA из `build/Rustgram-Debug.ipa`.
- **Подпись Apple**: сертификат .p12 + профиль в `keychain/` (см. README), затем
  `kxbuild build ios/Rustgram.xcodeproj --install`.
- RootHide: DEB/Sileo/Zebra-пакеты **не собираются** — это исключено требованием;
  приложение ставится как IPA (TrollStore/подпись).

## AutoFix в сборке

Оба входа запускают `cargo run -p rustgram-autofix -- --fix`: безопасный ремонт
(конфиги/темы из встроенных значений, chmod скриптов, регенерация биндингов,
создание каталогов) с бэкапами в `logs/autofix-backups/` и отчётом
`logs/autofix-report.md`. Манифесты Cargo автоматически не переписываются
(кроме синхронизации версий крейтов) — структурные проблемы требуют человека.

## Статусы проверенных платформ

| Цель | Статус |
| --- | --- |
| Linux x86_64 (debug/release, тесты) | TESTED |
| iOS arm64 (`aarch64-apple-ios`, кросс) | BUILD-READY (нет Apple SDK в среде проверки) |
| iOS arm64 (on-device, RootHide) | BUILD-READY (скрипт проверен `bash -n`; прогон на устройстве не выполнялся) |
| arm64e | UNSUPPORTED |
| iOS Simulator | недоступен в Linux-пути (device-only) |
