# Отчёт: поддержка плагинов exteraGram в Rustgram

Дата: 2026-12-07
Статус: реализовано и покрыто тестами; сборка на устройстве не проверялась (нет iPhone в этом окружении).

## Что сделано

Создан движок плагинов формата exteraGram (Python-подмножество, SDK 1.4.4.3)
в `crates/rustgram-core/src/plugin/` и встроен в iOS-приложение:

| Файл | Назначение |
| --- | --- |
| `py_parse.rs` | Лексер + парсер Python-подмножества (классы, методы, try/except, f-строки, comprehension, срезы, %, слайсы, метаданные `__id__`...) |
| `py_interp.rs` | Однопоточный интерпретатор (Rc-значения), встроенные функции (len/str/isinstance/getattr/range/sorted/json...), бюджет шагов 4M на вызов |
| `sdk.rs` | Shim SDK: BasePlugin (жизненный цикл, get/set_setting, add_hook, add_on_send_message_hook, add_menu_item), HookResult/HookStrategy, AppEvent, MenuItemData/MenuItemType, ui.settings (Header/Divider/Switch/Input/EditText/Selector/Text), typing, json |
| `host.rs` | Установка (.plugin/.py/zip+refmap), валидация метаданных, персистентность (index.json + sources/<id>.py), обработка исходящих, изоляция сбоев |
| `mod.rs` | PluginManager — выделенный поток + каналы (все значения Send), ручка для UniFFI |

Интеграция в приложение:
- `AppModel.swift` — состояние плагинов, установка файлов, прокси отправки
  (текст и подписи к медиа проходят через хуки; отмена — с объяснением),
  события приложения, вызов пунктов меню;
- `RustgramApp.swift` — scenePhase → AppEvent.RESUME/PAUSE;
- `SettingsView.swift` — раздел «Плагины exteraGram» (движок + список);
- `PluginView.swift` (новый) — список плагинов, экран плагина: статус,
  описание, метаданные, настройки (все поддерживаемые строки), журнал,
  удаление; оформление следует активной теме;
- `ChatView.swift` — пункты MESSAGE_CONTEXT_MENU в контекстном меню
  сообщения, CHAT_ACTION_MENU — кнопка ⋯ в тулбаре чата.

## Честные границы (отвергается с объяснением, а не молча)

- PIP-зависимости (`__requirements__`) — «установка PIP-пакетов не поддерживается на iOS»;
- `android_utils`/`hook_utils`/`client_utils`/`extera_utils.*`/`intents`/Elyx —
  причина в тексте ошибки для каждого модуля;
- `ui.*` кроме `ui.settings` — «работает с Android UI»;
- `Custom(...)`-строки настроек — требуют Java-view;
- `add_hook("TL_...")` кроме `TL_messages_sendMessage` — «работаем через TDLib JSON API»;
- DRAWER_MENU/MAIN_MENU/PROFILE_ACTION_MENU — нет таких меню на iOS;
- `__sdk_version__` > 1.4.4.3 — «Rustgram реализует 1.4.4.3»;
- `__app_version__` (версия exteraGram) — не проверяется, показывается предупреждение.

## Официальный пример

Неизменённый «First Plugin» с plugins.exteragram.app исполняется:
`.hello Alice` → `Hello, Alice!`, без имени → usage-подсказка, шаблон
настраивается и переживает перезапуск, сломанный шаблон даёт понятное
сообщение об ошибке плагина.

## Тесты

`cargo test -p rustgram-core` — **52 passed, 0 failed** (26 движок + 26 плагины).
Полный вывод: `logs/test-run.log`.

Ключевые сценарии плагинов: перезапись команды, настройки+персистентность,
CANCEL/MODIFY/MODIFY_FINAL-цепочки, pre_request-алиас, меню (регистрация и
вызов с контекстом сообщения), app-события, бюджет против бесконечного цикла,
изоляция сломанного плагина, zip-архив, канал-менеджер (Send), отклонения
неподдерживаемых API с точными сообщениями.

## Не проверено / риски

- Нативная сборка iOS (Xcode/kxbuild) в этом окружении недоступна — Swift-код
  написан по сгенерированным UniFFI-биндингам (перегенерированы и приложены),
  но не компилировался Xcode.
- Реальная установка на iPhone и ручной прогон плагинов.
- Производительность интерпретатора на очень тяжёлых плагинах ограничена
  бюджетом 4M шагов на вызов (~десятки мс) — при превышении плагин
  помечается ошибкой, отправка продолжается.
