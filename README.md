# Rustgram — клиент Telegram для iOS с Rust-ядром

**Версия: 1.3.0-b1** · Разработчики: [@gotovoid](https://t.me/gotovoid) и [@gexego](https://t.me/gexego)

Рабочий каркас клиента: вся логика работы с Telegram живёт в Rust, интерфейс — на SwiftUI. Rust общается с официальной библиотекой **TDLib** через её JSON API, а со Swift — через **UniFFI**.

```
SwiftUI (AppModel, AuthView, ChatListView, ChatView)
        │  UniFFI
        ▼
rustgram-core (engine, кеш чатов/сообщений, авторизация)
        │
        ├── rustgram-plugins (движок плагинов exteraGram:
        │     интерпретатор, AST-метаданные, хуки, настройки, host-мост)
        │  td_json_client_* FFI
        ▼
TDLib (MTProto, сеть, локальная база)
```

## Что уже работает в ядре

- полный поток авторизации TDLib (телефон → код → пароль → регистрация → Premium);
- автоматическая передача `setTdlibParameters` и ключа базы;
- кеш чатов с сортировкой по позиции из `chatListMain`;
- кеш сообщений, бесконечная прокрутка истории вверх без ручной кнопки и отправка текста с «оптимистичной» локальной записью и заменой на реальный id;
- отправка фото (с перекодированием HEIC/любых изображений в JPEG), видео и документов, а также отображение и воспроизведение входящих медиа;
- форум-группы: список тем через `getForumTopics`, отдельная история и отправка сообщений в выбранную тему;
- профиль: имя, username, телефон и аватар через `getMe`/`downloadFile`;
- статус присутствия собеседника личного чата: `userStatus*` из TDLib
  (в сети / был(а) недавно / на неделе / в месяце) — без выдуманных статусов;
- обработка обновлений `updateNewMessage`, `updateMessageSendSucceeded`, `updateChat*`, `updateUser`, `updateUserStatus`, `updateFile` и т.д.;
- снимки состояния для Swift и колбэки `ClientObserver`.

Логика покрыта тестами на scripted-транспорте (без сети и без TDLib):

```bash
cargo test --workspace
```

## Два первичных входа сборки

| Команда | Где | Что делает |
| --- | --- | --- |
| `./build-linux.sh` | Linux | проверки → AutoFix → fmt/clippy/check/test → debug+release → (опция `--ios`) кросс-сборка → отчёт |
| `./build-ios.sh` | iPhone (RootHide) | детект среды/RAM → авто-параллелизм → OOM-защита → check/test/build возможного → отчёт |

Подробности и статусы платформ (arm64 BUILD-READY, arm64e UNSUPPORTED): [BUILD.md](BUILD.md).
Архитектура — [ARCHITECTURE.md](ARCHITECTURE.md), настройки — [CONFIGURATION.md](CONFIGURATION.md),
плагины и мост — [PLUGINS.md](PLUGINS.md), типовые проблемы — [TROUBLESHOOTING.md](TROUBLESHOOTING.md),
аудит — [AUDIT_REPORT.md](AUDIT_REPORT.md), план работ — [ROADMAP.md](ROADMAP.md),
тесты — [TEST_REPORT.md](TEST_REPORT.md).

## Самодостаточный сурс (офлайн)

Архив содержит всё для сборки без интернета: крейты crates.io
(`vendor/crates/` + `.cargo/config.toml`), исходник TDLib 1.8.71 с уже
сгенерированными TL-файлами (`vendor/td/`), тарболлы gperf и OpenSSL
(`vendor/tools/`), готовый `ios/Rustgram.xcodeproj` и свежие UniFFI-биндинги.
Скачивать при сборке ничего не нужно; сеть нужна только один раз для
инструментов машины (Rust, cmake, kxbuild + iOS SDK). Детали — в
[BUILD.md](BUILD.md), раздел «Офлайн-сборка».

## Сборка под iOS (продвинутые пути)

Есть два дополнительных пути: на macOS через Xcode и на Linux через `kxbuild` с SDK, скачанным от Apple.

На macOS одной командой:

```bash
bash scripts/build-macos.sh --open
```

Она проверит Xcode, при необходимости поставит XcodeGen, соберёт TDLib и Rust-ядро, создаст `ios/Rustgram.xcodeproj` и откроет его. На Linux вместо этого используйте `scripts/build-ios-linux.sh` (см. ниже).

Ручной вариант:

```bash
brew install xcodegen
bash scripts/build-tdlib-ios.sh  # один раз: TDLib -> libtdjson-static.xcframework
bash scripts/build-ios-dependencies.sh
cd ios && xcodegen generate
open Rustgram.xcodeproj
```

Build phase «Build Rust core and Swift bindings» сама соберёт staticlib под `aarch64-apple-ios` и сгенерирует Swift-файлы UniFFI в `ios/Rustgram/Generated`. Сборка device-only: симулятор в Linux-окружении недоступен, но на macOS можно добавить симуляторные слайсы в XCFramework и в `lipo`.

### Сборка на Linux

`kxbuild` умеет читать `.xcodeproj` и собирать iOS-приложение на Linux через Swift 6.4 + Linux clang/lld. Ему всё равно нужен iOS SDK от Apple:

```bash
curl -fsSL https://www.kxbuild.net/install.sh | bash   # kxbuild + Swift 6.4
# Скачайте Xcode_*.xip со своего Apple ID или iPhoneOS.platform.zip + toolchain.zip
# и положите архив в ~/Downloads, затем:
kxbuild doctor
bash scripts/build-ios-linux.sh   # при необходимости сам соберёт XcodeGen из исходников
```

`kxbuild doctor` может ругаться на отсутствующие CocoaPods/rsync/zip/cmake — для этого проекта они не нужны. Главное, чтобы в конце не осталось предупреждение «iOS SDK is not installed yet».

SDK 27.1 нужен только как инструмент сборки: в `ios/project.yml` выставлен `deploymentTarget iOS 16.0`, и код использует API не новее iOS 16 (`NavigationStack` и т.п.). Приложение остаётся совместимым с iOS 16+.

Ограничения Linux-пути: нет iOS Simulator — запуск только на реальном iPhone. Установить можно через TrollStore (без сертификата) или обычной подписью Apple Development. `scripts/build-ios-linux.sh` при отсутствии `libtdjson-static.xcframework` сам кросс-соберёт TDLib (исходники в `vendor/td`, OpenSSL собирается из исходников) и упакует XCFramework. Пересобрать его вручную можно через `bash scripts/build-tdlib-ios-linux.sh`.

## Установка

### TrollStore (без сертификата)

Подходит, если на iPhone стоит TrollStore (iOS 14.0–16.6.1, а также 17.0). На iOS 16.7+ TrollStore не работает — нужна обычная подпись.

1. Соберите приложение:
   ```bash
   cd /home/Plus_Minus/Projects/rustgram-ios
   bash scripts/build-ios-linux.sh
   ```
   На выходе будет `build/Rustgram-Debug.ipa` — unsigned, TrollStore подпишет его сам.
2. Перекиньте IPA на iPhone любым способом:
   - по локальной сети: `cd build && python3 -m http.server 8000`, затем в Safari на iPhone откройте `http://<IP-компьютера>:8000/Rustgram-Debug.ipa`;
   - или отправьте файл себе в «Избранное» Telegram и сохраните в «Файлы»;
   - или через USB/MTP.
3. В «Файлах» нажмите на IPA → «Поделиться» → **TrollStore**, либо откройте TrollStore, нажмите **+** и выберите IPA.
4. Подтвердите установку. Сертификат, UDID и provisioning profile не нужны.

Если `.app` уже собран, а IPA нет: `bash scripts/package-ipa.sh` упакует его в `build/Rustgram-unsigned.ipa`.

### Установка с подписью Apple

1. Получите Apple Development сертификат (`.p12` с приватным ключом) и development provisioning profile, в который добавлен UDID вашего iPhone.
2. Положите их в `keychain/` в корне проекта вместе с `password.properties`:
   ```properties
   development.p12=пароль_от_p12
   ```
   Имя файла должно совпадать с ключом, без кавычек. Проект подписан как `com.rustgram.ios`; если в профиле другой bundle ID, переопределите его: `-D PRODUCT_BUNDLE_IDENTIFIER=...`.
3. Подключите iPhone по USB, доверьте компьютеру и включите Developer Mode (Settings → Privacy & Security → Developer Mode).
4. Соберите и установите:
   ```bash
   kxdevice doctor
   kxbuild build ios/Rustgram.xcodeproj --install
   ```
   Либо `kxbuild run ios/Rustgram.xcodeproj` — собрать, установить и сразу запустить с логами.

Скрипт `scripts/build-ios-linux.sh` всегда собирает unsigned IPA для TrollStore. Для установки с подписью используйте `kxbuild build ... --install` с сертификатом в `keychain/`.

## Плагины exteraGram

Rustgram исполняет плагины формата [exteraGram](https://plugins.exteragram.app/docs)
(Python-подмножество, SDK 1.4.4.3) в собственном изолированном интерпретаторе —
без Python-рантайма и без Android-зависимостей.

Что поддерживается честно:

- метаданные `__id__`/`__name__`/`__version__`/`__author__`/`__description__`/`__category__` (проверяются как в exteraGram);
- жизненный цикл: `on_plugin_load`, `on_plugin_unload`, `on_app_event` (START/STOP/PAUSE/RESUME);
- настройки: `create_settings` со строками Header, Divider, Switch, Input, EditText, Selector, Text; `get_setting`/`set_setting`/`export_settings`/`import_settings` (сохраняются между перезапусками);
- хук `on_send_message_hook` (и `pre_request_hook` для `TL_messages_sendMessage`): стратегии HookStrategy.DEFAULT/CANCEL/MODIFY/MODIFY_FINAL; перехватывается и текст, и подписи к медиа;
- меню: `MenuItemType.MESSAGE_CONTEXT_MENU` (долгое нажатие на сообщение) и `CHAT_ACTION_MENU` (кнопка ⋯ в чате);
- `self.logger` — журнал плагина виден на его экране в настройках;
- файлы `.plugin`/`.py` и zip-архивы с `main.py` (в том числе refmap).

Что отвергается с понятной ошибкой (а не «молча не работает»):

- PIP-зависимости (`__requirements__`) — установка пакетов на iOS недоступна;
- Android/Java API: `android_utils`, `hook_utils`, `client_utils`, `extera_utils.*`, `ui.*` (кроме `ui.settings`), `intents`, Java-классы;
- Xposed-хуки, рефлексия, Custom-строки настроек с Java-view, Elyx-архивы;
- перехват TL-запросов кроме `TL_messages_sendMessage` (Rustgram работает через TDLib JSON API);
- `__sdk_version__` выше реализованной (1.4.4.3).

Установка: Настройки → Плагины exteraGram → включить движок → «Установить из файла»
(или «Поделиться → Rustgram» на .plugin-файле). Новый плагин выключен по умолчанию —
включите его вручную. Ошибки загрузки показываются на экране плагина, журнал — там же.

Интерпретатор однопоточный (выделенный поток) и ограничен бюджетом шагов на каждый
вызов: зависший плагин помечается ошибкой и не блокирует отправку сообщений.

## Оформление: три визуальные системы

- **Material You** — тон-палитры от акцента, light/dark, настраиваемая
  интенсивность акцента (Настройки → Оформление);
- **NothingUI** — монохром, точечная сетка, красный акцент, мгновенный отклик;
- **Liquid Morph** — стекло, слои глубины, морфинг форм пузырей.

Темы — это данные: валидируются и переопределяются файлами
`Documents/config/themes/*.json` (Rust), переключение без рестарта,
настройки переживают перезапуск (Configuration Manager, схема v2, бэкапы).

## tg-ws-proxy — встроенный WebSocket-мост к TDLib

Настройки → Сеть: локальный мост (`ws://127.0.0.1:8085`) к **выделенному**
инстансу TDLib (отдельная сессия; параметры — первым запросом
`setTdlibParameters` от подключившегося инструмента). Мультиплексирование по
`@extra`, broadcast обновлений, heartbeat, лимиты, токен-авторизация,
статистика, реконнект с backoff. WebSocket — транспорт для TDLib JSON;
MTProto остаётся внутри TDLib. Отдельный бинарник:
`tg-ws-proxy serve|connect`. Подробности: [PLUGINS.md](PLUGINS.md).

## api_id и api_hash

Telegram не разрешает использовать чужие ключи API. Получите свои на <https://my.telegram.org/apps> и заполните `ios/Rustgram/Telegram-Config.plist`:

```xml
<key>API_ID</key><integer>123456</integer>
<key>API_HASH</key><string>0123456789abcdef0123456789abcdef</string>
```

Файл добавлен в target как ресурс. Не коммитьте реальные ключи.
**В архив поставки реальные ключи не включаются** — там шаблон
(`cargo run -p rustgram-autofix -- --fix` создаст его и напомнит заполнить).

## Ограничения

- Это не клон всего Telegram: реализованы авторизация, список чатов, личные чаты, форум-темы, история, профиль и базовые медиа. Звонки, секретные чаты, push-уведомления, реакции, опросы, стикеры-анимации и синхронизация контактов пока не реализованы.
- «Все сессии разлогинились» — часто серверная антифрод-реакция Telegram при подозрительных логинах. Митигация: отдельный тестовый аккаунт, стабильный IP, собственный `api_id`, без частых повторных попыток входа. Гарантировать клиентом нельзя. Кнопка «Выйти» завершает только текущую сессию.
- История загружается страницами по мере прокрутки, а не целиком: для чатов с сотнями тысяч сообщений это единственный безопасный вариант.
- TDLib собирается как статический XCFramework — iOS отклоняет приложения с собственными `.dylib`.
- Для публикации в App Store потребуется собственный api_id, политика конфиденциальности и прохождение проверки Telegram по использованию TDLib.
- Версия собирается под реальное устройство (arm64); слайсов симулятора нет, поэтому `xcodebuild --sdk iphonesimulator` не сработает.
- Плагины exteraGram исполняются в собственном интерпретаторе подмножества Python: без PIP, без Android/Java API и без Xposed (см. раздел «Плагины exteraGram»). Полная совместимость со всеми плагинами exteraStore не заявляется.

## Структура

```
crates/rustgram-core/src/
  lib.rs        — публичный API UniFFI (включая плагины и настройки)
  engine.rs     — цикл приёма обновлений и кеш состояния
  model.rs      — типы, доступные Swift
  settings.rs   — AppSettings (Configuration Manager), темы, WsProxyBridge
  json.rs       — разбор JSON TDLib
  transport.rs  — FFI к td_json_client_*
crates/rustgram-plugins/src/ — движок плагинов exteraGram:
  py_parse.rs   — лексер/парсер Python-подмножества (AST с метаданными __id__...)
  py_interp.rs  — интерпретатор (бюджет шагов на вызов)
  sdk.rs        — shim SDK exteraGram 1.4.4.3 (BasePlugin, хуки, настройки)
  host.rs       — установка, персистентность, изоляция сбоев
  lib.rs        — PluginManager: host-мост (выделенный поток + каналы)
  tests.rs      — тесты движка (официальный пример .plugin)
crates/rustgram-config/src/ — Configuration Manager:
  lib.rs        — схема v2, валидация, миграции, бэкапы, восстановление
  themes.rs     — Material You / NothingUI / Liquid Morph как данные
  tests.rs      — 18 тестов менеджера конфигурации
crates/tg-ws-proxy/src/ — WebSocket-мост к TDLib JSON:
  server.rs     — сессии, @extra-маршрутизация, heartbeat, лимиты
  upstream.rs   — выделенный td_json_client (фича tdlib-ffi)
  forwarder.rs  — исходящий режим с реконнектом (backoff)
  tests.rs      — 13 loopback-тестов (реальный WS, мок-upstream)
crates/rustgram-autofix/src/ — AutoFix: план → бэкап → правка → отчёт
config/         — шаблоны конфигурации и тем (переопределения)
ios/            — SwiftUI-приложение и XcodeGen-спецификация
  Rustgram/AppModel.swift      — мост к Rust, состояние экранов, плагины, мост
  Rustgram/SettingsView.swift  — настройки: темы, производительность, сеть
  Rustgram/ChatListView.swift  — список чатов и переход в форум-темы
  Rustgram/TopicListView.swift — список тем форум-группы
  Rustgram/ChatView.swift      — переписка, медиа, реакции с переносом строк
                               — и статус присутствия собеседника
  Rustgram/PluginView.swift    — список и настройки плагинов exteraGram
  Rustgram/ProfileView.swift   — профиль и выход из аккаунта
build-linux.sh  — первичный вход: сборка на Linux (полный цикл)
build-ios.sh    — первичный вход: сборка на iPhone (RootHide)
scripts/        — TDLib, биндинги, упаковка (вызываются первичными входами)
logs/           — журналы сборок и отчёты проверок
```

Тесты ядра, плагинов, конфигурации, моста и AutoFix:

```bash
cargo test --workspace   # 94 теста: движок (29) + плагины (26) + конфиг (18) + ws-proxy (13) + autofix (8)
```
