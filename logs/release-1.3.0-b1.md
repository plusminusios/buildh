# Rustgram 1.3.0-b1 — отчёт о выпуске

Дата: 2026-12-07
Версия: **1.3.0-b1** · Разработчики: @gotovoid и @gexego
База: чекпоинт `rustgram-ios-visual-checkpoint-20261206-190741` (продолжение
недоделанного плана прошлой сессии; см. `logs/fixes-2026-12-07.md`).

## 1. Пять несоответствий Rust–TDLib исправлены (+ регрессионные тесты)

Сверено со схемой `vendor/td/td/generate/scheme/td_api.tl`:

| # | Запрос | Было | Стало |
| --- | --- | --- | --- |
| 1 | `setTdlibParameters` | не отправлялся обязательный `database_encryption_key` (bytes) | отправляется пустой ключ (base64 `""` = база без шифрования) |
| 2 | `setAuthenticationPhoneNumber` | отсутствовало обязательное поле `settings` | `"settings": null` (по документации TDLib — «pass null to use default settings») |
| 3 | `viewMessages` | отсутствовало обязательное поле `source` | `messageSourceChatHistory`, для форум-топиков — `messageSourceForumTopicHistory` |
| 4 | `registerUser` | отсутствовал обязательный `disable_notification` | отправляется `false` (уведомлять контакты о регистрации) |
| 5 | `getChats` | отправлялись удалённые из схемы `offset_order`/`offset_chat_id` (пагинация по схеме TDLib 1.7) | только `chat_list` + `limit`; лимит растёт с кешем (кеш + 50), т.к. в TDLib 1.8+ getChats возвращает чаты с начала списка; архив — `chatListArchive` + лимит 100 |

Новые тесты: `register_user_request_matches_tdlib_schema`,
`archived_chats_request_matches_tdlib_schema`,
`presence_from_user_is_exposed_on_private_chat`; обновлены
`authorization_flow…` (проверки `database_encryption_key` и `settings`),
`opening_chat_marks_incoming_messages_read` и
`topic_history_is_isolated…` (проверки `source`),
`load_chats_requests_next_page…` (лимит 52 = 2+50, без offset-полей).

## 2. Сборщики

- `build-ios-linux.sh`: автоматический `kxbuild doctor || true` **удалён** —
  doctor может менять установленную SDK, а `|| true` прятал его ошибки.
  Теперь скрипт только проверяет наличие kxbuild/Swift/SDK и останавливает
  сборку с диагностикой; doctor пользователь запускает вручную один раз.
- macOS `build-tdlib-ios.sh` — статический XCFramework (CMake-сборка +
  `libtool -static` + ручной Info.plist), без динамического dylib из
  `vendor/td/example/ios` (было исправлено в прошлой сессии, проверено).
- Все 6 скриптов пишут журналы в `logs/` по умолчанию (`tee` с меткой
  времени) — проверено, `bash -n` проходит.

## 3. Крейт rustgram-plugins

Движок плагинов exteraGram выделен из `rustgram-core/src/plugin/`
в отдельный крейт `crates/rustgram-plugins`:

- `py_parse.rs` — лексер/парсер Python-подмножества, AST с метаданными
  (`__id__`, `__name__`, `__version__`, `__author__`, `__description__`,
  `__category__`);
- `py_interp.rs` — интерпретатор (бюджет 4M шагов на вызов);
- `sdk.rs` — shim SDK 1.4.4.3: хуки, настройки, ui.settings, жизненный цикл;
- `host.rs` — установка/персистентность/изоляция сбоев;
- `lib.rs` — `PluginManager`, host-мост (выделенный поток + каналы).

`rustgram-core` подключает его зависимостью (`pub use rustgram_plugins as
plugin` — все пути `crate::plugin::…` сохранены), зависимость `zip`
переехала в новый крейт. Версии обоих крейтов — `1.3.0-b1`.

## 4. Тесты плагинов

26 тестов движка переехали в `rustgram-plugins/src/tests.rs` без изменений
сценариев: официальный пример «First Plugin» исполняется **без единой правки
исходника**, отклонение неподдерживаемых API (PIP, android_utils, ui.*,
Custom-строки, TL-хуки кроме sendMessage, DRAWER_MENU, sdk > 1.4.4.3) —
с точными сообщениями. Все зелёные.

## 5. Swift: интеграция плагинов в сборку

**Найдено и исправлено критичное:** приложенные в чекпоинте UniFFI-биндинги
`ios/Rustgram/Generated/RustgramCore.swift` были УСТАРЕВШИМИ — в них
отсутствовало всё плагинное API (installPlugin, pluginsList, меню, хуки…),
хотя AppModel/PluginView его вызывают. Биндинги регенерированы
(`cargo run --bin uniffi-bindgen --features bindgen`) и сверены: все вызовы
Swift совпадают с сигнатурами. Дополнительно проверено:

- `project.yml`: PluginView.swift в сорсах (подхват из `Rustgram/`),
  prebuild-фаза `build-ios-dependencies.sh`, document types для
  «Поделиться → Rustgram» (.plugin/.py), XCFramework-зависимость;
- `dependencies.sh`: собирает workspace (rustgram-plugins автоматически
  собирается как зависимость rustgram-core);
- проводка хука отправки: `AppModel.processOutgoing` →
  `processOutgoingMessage` (текст и подписи к медиа), отмена с объяснением.

## 6. Swift: визуальные улучшения (по design/visual-audit-pass-2.md)

1. **Статус присутствия** — теперь честный: Rust разбирает `userStatus*`
   (online/offline/recently/lastWeek/lastMonth), кеширует по `updateUser`/
   `updateUserStatus`, для личных чатов заполняет `ChatInfo.presence`
   (при отсутствии пользователя сам шлёт `getUser`, ошибка — тихая).
   Заголовок чата показывает «в сети» (акцентным цветом) / «был(а) недавно» /
   «заходил(а) на этой неделе» / «заходил(а) в этом месяце»; для не-личных
   чатов — прежний честный тип. Никаких выдуманных статусов.
2. **Перенос реакций** — цепочки реакций укладываются через собственный
   `ReactionFlowLayout` (протокол Layout, iOS 16): длинные цепочки переносятся
   на новые строки вместо обрезания.
3. **Адаптивный отступ** — противоположный отступ пузыря (было фиксированные
   40 pt) уменьшается до 12 pt на accessibility-размерах текста: ширину
   получают сообщения, а не воздух.
4. **Dot-аватары** — в теме Dot аватары строго монохромные (тональная
   заливка + нейтральная обводка): ни радуга инициалов, ни красного акцента.
5. **Доступность** — метки VoiceOver у реакций («Реакция X, количество: N»,
   выбранная — trait isSelected), у пунктов выбора реакции, у заголовка чата
   (имя + присутствие); проверены все иконочные кнопки — пустых не осталось.

## 7. Гигиена кода

- `cargo clippy --workspace --all-targets` — **0 предупреждений**
  (почищены 25+ замечаний, удалены мёртвые `archive_order` и мёртвый
  параметр `reply_preview`);
- `cargo build --release` — успешно;
- `bash -n` всех скриптов — ок.

## Финальный прогон

`cargo test --workspace` — **55 passed, 0 failed**
(rustgram-core: 29, rustgram-plugins: 26). Полный вывод: `logs/test-run.log`.

## Что НЕ проверено (честно)

- Нативная сборка iOS (Xcode/kxbuild) — нет Apple-окружения в этом
  контексте; Swift-код изменён по сгенерированным биндингам и синтаксису
  iOS 16, но не компилировался Xcode.
- Установка на iPhone и ручной прогон (включая RUN-проверки трёх тем).
- Поведение присутствия на живом аккаунте (тесты — на scripted-транспорте).

## Дополнение (вторая сессия 2026-12-07): самодостаточный сурс

Архив доведён до полностью офлайн-сборки: восстановлены все «неменявшиеся»
файлы (2365 шт., включая vendor/td и 7 Swift-вью), TL-исходники TDLib
сгенерированы заранее (gperf на машине не нужен), крейты crates.io
завендорены в `vendor/crates/` + `.cargo/config.toml`, OpenSSL и gperf —
тарболлами в `vendor/tools/`, готовый `ios/Rustgram.xcodeproj` синхронен с
`project.yml` (PluginView.swift, версия 1.3.0-b1, типы документов плагинов).
Исправлен баг обоих TDLib-скриптов: проверка генерации смотрела не в тот
каталог (`td/telegram/` вместо `td/generate/auto/td/telegram/`), из-за чего
gperf требовался при каждой сборке. Биндинги UniFFI перегенерированы из
текущего ядра. Итог: `cargo test --workspace --offline` — 94 passed, 0 failed;
release-сборка, clippy и fmt — чисто. Подробности: `logs/offline-source-2026-12-07.md`.
