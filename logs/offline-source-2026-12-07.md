# Журнал: самодостаточный сурс 1.3.0-b1 (офлайн)

Дата: 2026-12-07 (вторая сессия)
Задача: «фикси всё, добавь всё что надо для сборки в наш сурс — абсолютно все
файлы, он это не скачает» — превратить исходник в полностью самодостаточный,
собираемый без интернета.

## 1. Восстановлен полный исходник

Чекпоинт-каталог прошлой сессии содержал только изменённые файлы (48 шт.:
новые крейты, конфиги, доки, логи). Из него были утрачены 2365 файлов,
которые «не менялись» и потому не попали в набор: весь `vendor/td` (TDLib),
`crates/rustgram-core/src/transport.rs`, `src/bin/uniffi-bindgen.rs`,
`uniffi.toml`, 7 Swift-вью (AuthView, ContactsView, ContentView, GiftsView,
ProfileView, TopicListView, ChatProfileView), `Info.plist`,
`Rustgram-Bridging-Header.h`, `Assets.xcassets`, `Generated/`,
`Rustgram.xcodeproj`, `scripts/merge-static-libs.py`, `scripts/build-ios.sh`
(macOS-версия), `design/`. Всё восстановлено наложением чекпоинта поверх
базы-архива `rustgram-ios-visual-checkpoint-20261206-190741` и сверено:

- `lib.rs` объявляет ровно те модули, что лежат в дереве;
- workspace-манифест совпадает с набором крейтов;
- все 94 теста проходят (см. ниже), т.е. ничего потерянного не осталось.

## 2. Найден и исправлен баг в обоих TDLib-скриптах

Проверка «исходники уже сгенерированы» смотрела на
`vendor/td/td/telegram/td_api_0.cpp`, но генератор кладёт файлы в
`vendor/td/td/generate/auto/td/telegram/td_api_0.cpp`. Из-за этого генерация
(нативная cmake-конфигурация + gperf) выполнялась бы при каждой сборке.
Исправлено в `scripts/build-tdlib-ios-linux.sh` и `scripts/build-tdlib-ios.sh`
(macOS): проверка теперь смотрит в `td/generate/auto/td/telegram/`.

## 3. TL-исходники TDLib сгенерированы заранее

`prepare_cross_compiling` выполнен в среде подготовки (cmake 4.5.1 +
собранный из вендора gperf 3.1): в `vendor/td/td/generate/auto/` теперь лежат
td_api_0..9.cpp, td_api_json_0..9.cpp, telegram_api_*, secret/e2e/mtproto.
Проверено по сгенерированному `td_api.h`: `setAuthenticationPhoneNumber`
содержит `settings_`, `registerUser` — `disable_notification_`,
`messageSourceChatHistory` существует (ровно та схема, под которую сделаны
5 исправлений Rust–TDLib из релиза). Следствия для машины сборки:

- gperf больше не нужен (в `vendor/tools/gperf-3.1.tar.gz` лежит запасной
  tarball на случай, если кто-то удалит auto/);
- нативная cmake-конфигурация для генерации не запускается — кросс-сборка
  идёт сразу.

## 4. Всё, что скрипты качали из сети, — в вендоре

| Что | Откуда качал | Теперь |
| --- | --- | --- |
| крейты crates.io | crates.io | `vendor/crates/` (103 МБ) + `.cargo/config.toml` (source replacement, `[net] offline=true`) |
| OpenSSL 3.5.7 | github.com | `vendor/tools/openssl-3.5.7.tar.gz` (51 МБ); скрипт копирует его в кеш, curl — только запасной путь |
| gperf 3.1 | ftp.gnu.org | `vendor/tools/gperf-3.1.tar.gz`; тот же приоритет |
| tdlib/td | github.com | `vendor/td/` в архиве; clone — только если каталог действительно пуст (проверка по `CMakeLists.txt`, не по `.git`) |
| XcodeGen | github.com + SwiftPM | в архиве лежит готовый `ios/Rustgram.xcodeproj`; если XcodeGen установлен — проект перегенерируется из `project.yml`, если нет — используется готовый (офлайн), и только при полном отсутствии обоих остаётся старый путь с сетью |

## 5. Готовый .xcodeproj приведён в соответствие с project.yml

- добавлен `PluginView.swift` (PBXFileReference + PBXBuildFile + группа +
  фаза Sources);
- `Info.plist`: версия `1.3.0-b1` (была 1.0) и типы документов плагинов
  (`CFBundleDocumentTypes` + `UTExportedTypeDeclarations` — «Поделиться →
  Rustgram» для .plugin/.py), как в `project.yml`;
- в `project.yml` продублированы `CFBundleShortVersionString`/`CFBundleVersion`,
  чтобы перегенерация XcodeGen не сбрасывала версию.

## 6. UniFFI-биндинги перегенерированы

`ios/Rustgram/Generated/` собран заново из текущего ядра (`RustgramCore.swift`
199 КБ против устаревших 117 КБ из старого архива; плагинное API, настройки,
темы, ws-proxy на месте). Проверено: офлайн-генерация (`--offline`) даёт
байт-в-байт тот же файл, все вызовы Swift совпадают с сигнатурами.

## 7. Финальные проверки (все — офлайн, через vendor/crates)

- `cargo test --workspace --offline` — **94 passed, 0 failed**
  (autofix 8, config 18, core 29, plugins 26, ws-proxy 13);
  полный вывод: `logs/test-run.log`;
- `cargo build --workspace --release --offline` — успешно;
- `cargo clippy --workspace --all-targets` — 0 предупреждений;
- `cargo fmt --check` — ок;
- `cargo run -p rustgram-autofix -- --fix` — все проверки OK/инфо,
  биндинги свежие, синтаксис 9 скриптов ок;
- `bash -n` всех 9 скриптов — ок.

## Чего в архиве нет и почему

- `target/` (3.7 ГБ сборочного кеша) — воспроизводится сборкой;
- `vendor/td/.git` и `vendor/td/native-build` — метаданные и кеш прошлой
  нативной конфигурации: для сборки не нужны (проверки по файлам исходника),
  а чужой CMakeCache только мешал бы;
- Rust-тулчейн, cmake, kxbuild + iOS SDK — инструменты машины, их ставит
  пользователь один раз (README/BUILD.md это оговаривают).

## Не проверено (честно)

- Нативная iOS-сборка на kxbuild/Mac — в среде подготовки нет Apple SDK;
  скрипты проверены `bash -n`, логика путей — по фактическим файлам вендора.
- Компиляция Swift-кода Xcode/kxbuild (биндинги сверены по сигнатурам).
