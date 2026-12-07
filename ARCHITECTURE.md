# ARCHITECTURE.md — архитектура Rustgram

Версия: 1.3.0-b1 · Rust — первичный язык всей логики; Swift/ObjC — только UI
и системная интеграция iOS.

```
SwiftUI (AuthView, ChatListView, ChatView, SettingsView, PluginView, …)
   │  UniFFI 0.33 (Generated/RustgramCore.swift + FFI.h)
   ▼
┌────────────────────────── Cargo Workspace ──────────────────────────┐
│ rustgram-core          движок клиента: engine, json, transport,      │
│                        model, capi, settings (UniFFI-слой)           │
│   ├─ rustgram-plugins  плагины exteraGram: py_parse, py_interp,      │
│   │                    sdk (1.4.4.3), host, manager                  │
│   ├─ rustgram-config   Configuration Manager: схема v2, валидация,   │
│   │                    миграции, бэкапы, темы (Material You /        │
│   │                    NothingUI / Liquid Morph), тон-палитры        │
│   └─ tg-ws-proxy       WebSocket-мост к TDLib JSON: сервер           │
│                        (@extra-мультиплексирование, heartbeat,       │
│                        лимиты, статистика, реконнект c backoff),     │
│                        forwarder (исходящий режим), бинарник          │
└──────────────────────────────────────────────────────────────────────┘
   │ td_json_client_* FFI (фича tdlib-ffi)
   ▼
TDLib 1.8.71 (vendor/td, статический XCFramework) — MTProto, сеть, база
```

## Крейты и ответственность

| Крейт | Ответственность | Ключевые файлы |
| --- | --- | --- |
| `rustgram-core` | состояние клиента (авторизация, чаты, сообщения, медиа, форумы, профиль, присутствие), UniFFI API, склейка всех подсистем | `src/{lib,engine,json,model,transport,capi,settings}.rs` |
| `rustgram-plugins` | исполнение плагинов exteraGram в собственном интерпретаторе Python-подмножества; изоляция сбоев (бюджет шагов, отдельный поток) | `src/{py_parse,py_interp,sdk,host,lib,tests}.rs` |
| `rustgram-config` | единые настройки: JSON-схема v2, валидация с зажимом, миграции v1→v2, атомарная запись, ротация бэкапов, карантин порчи; темы как данные + переопределения из файлов | `src/{lib,themes,tests}.rs` |
| `tg-ws-proxy` | WebSocket-мост к выделенному инстансу TDLib (своя сессия/база); не туннель в UI-сессию и не MTProto | `src/{lib,server,forwarder,upstream,tests}.rs` |
| `rustgram-autofix` | безопасная диагностика/ремонт: план → бэкап → правка → проверка | `src/{lib,main,tests}.rs` |

## Ключевые решения

- **Транспорт ядра** — трейт `JsonTransport`: scripted-реализация для тестов без
  TDLib, `TdlibTransport` (фича `tdlib-ffi`) для iOS. Ядро тестируется на CI
  без сети и Apple SDK.
- **UniFFI-граница** — плоские записи (`model.rs`, `settings.rs`): всё
  `Send + Sync`, колбэки через `ClientObserver`. Биндинги регенерируются
  AutoFix/скриптами сборки при изменении ядра.
- **tg-ws-proxy upstream** — тоже трейт: `TdlibUpstream` (свой td_json_client,
  поток чтения → broadcast) или мок в тестах. Смерть upstream → реконнект
  фабрикой с экспоненциальным backoff (0.5с→30с, джиттер, максимум попыток),
  сессии живут, получают уведомления `rgwsUpstreamReconnecting/Restored`.
- **Мультиплексирование моста**: клиентские запросы без `@extra` получают
  автотег `rgws-<сессия>-<n>`; ответы маршрутизируются по сериализованному
  `@extra`, обновления (без владельца) рассылаются всем сессиям.
- **Темы** — данные в Rust (валидация, переопределения), поведение в Swift
  (стекло/морфинг Liquid Morph, точечная сетка NothingUI, тон-приглушение
  Material You). Переключение без рестарта (SwiftUI environment + статические
  данные тем), персистентность через Configuration Manager.
- **Настройки** — единственный файл `app-config.json` (Documents/config),
  схема версионирована; каждая запись проходит валидацию; при порче — карантин
  + восстановление из бэкапа (3 последних) или значений по умолчанию.
- **Сборка** — два первичных входа (см. BUILD.md); AutoFix встроен в оба;
  никаких обязательных ручных цепочек.

## Потоки данных (отправка сообщения)

1. `ChatView` → `AppModel.processOutgoing` → UniFFI `process_outgoing_message`.
2. Хуки плагинов exteraGram (`on_send_message_hook`, стратегии DEFAULT/CANCEL/
   MODIFY/MODIFY_FINAL) — в отдельном потоке интерпретатора с бюджетом шагов.
3. Ядро формирует `sendMessage` (топик — `message_thread_id`), локальная
   «оптимистичная» запись с отрицательным id.
4. `updateMessageSendSucceeded` заменяет локальную запись на реальную.

## RootHide

`build-ios.sh` детектирует `/var/jb` (bootstrap), дополняет PATH, не строит
rootful/rootless-профилей и не собирает DEB/Sileo/Zebra — по явному требованию.
Приложение распространяется как IPA (TrollStore/подпись).

## Telegram 13.5

Официальный iOS-клиент 13.5 (37946, 01.12.2026) собран на TDLib того же
поколения, что вендорена здесь (TDLib 1.8.71 — актуальный публичный релиз).
Rustgram не встраивает приложение Telegram; протокольный уровень определяется
TDLib. Смешивать версии приложения/MTProto/TDLib не нужно — см. AUDIT_REPORT §3.
