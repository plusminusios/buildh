# CONFIGURATION.md — настройки и конфигурация

Версия: 1.3.0-b1 · Configuration Manager — крейт `rustgram-config`.

## Где хранится

- **Приложение iOS**: `Documents/config/app-config.json` (переживает обновления
  приложения); бэкапы — `Documents/config/backups/config-<время>.json`
  (3 последних); переопределения тем — `Documents/config/themes/*.json`.
- **Репозиторий**: шаблоны и справочные копии — `config/default/app.json`,
  `config/themes/{material-you,nothing-ui,liquid-morph}.json`,
  `config/network/ws-proxy.json`. Битые файлы AutoFix восстанавливает из
  встроенных значений (с бэкапом).

## Схема (v2)

```jsonc
{
  "schema_version": 2,
  "appearance": {
    "theme": "material-you",      // material-you | nothing-ui | liquid-morph
    "dark_mode": "system",        // system | light | dark
    "accent_override": null,      // RGB, null = акцент темы
    "corner_radius_override": null,
    "accent_intensity": 1.0,      // 0.0–1.0, приглушение акцента (Material You)
    "animations": true,
    "transparency": true          // стекло/полупрозрачные панели
  },
  "performance": {
    "log_level": "info",          // error | warn | info | debug | trace
    "cache_max_messages_per_chat": 400,   // 50–5000 (зажимается)
    "plugin_step_budget": 4000000         // 100k–50M на вызов интерпретатора
  },
  "network": {
    "ws_proxy_enabled": false,
    "ws_proxy_bind": "127.0.0.1:8085",
    "ws_proxy_heartbeat_secs": 30,        // 5–300
    "ws_proxy_max_sessions": 4,           // 1–16
    "ws_proxy_auth_token": ""             // пусто = только localhost без токена
  },
  "plugins": { "engine_enabled": false },
  "developer": { "debug_logs": false }
}
```

## Гарантии

- **Валидация**: значения вне диапазонов зажимаются (не отбрасываются молча);
  список исправлений попадает в отчёт загрузки.
- **Миграции**: v1 (flat-тема `dot/material3/…`) → v2 автоматически;
  конфиг из будущего отвергается с понятной ошибкой, а не «молча».
- **Атомарная запись**: tmp + rename — обрыв питания не портит конфиг.
- **Восстановление**: повреждённый файл уходит в карантин
  `*.corrupt-<время>.json`, грузится последний бэкап, иначе — значения
  по умолчанию.
- **Экспорт/импорт**: Settings → Приложение → «Скопировать конфиг (JSON)»;
  `AppSettings.import_config(json)` валидирует и сохраняет.

## Темы

Три независимые визуальные системы (не пресеты):

| Тема | Характер | Ключевые поля |
| --- | --- | --- |
| Material You | тон-палитры от seed-акцента, light/dark поверхности, настраиваемая интенсивность акцента | `typography: default`, radius 16 |
| NothingUI | монохром, точечная сетка, красный акцент, мгновенный отклик | `dot_grid: true`, `typography: monospaced`, radius 7 |
| Liquid Morph | стекло (material), слои глубины, морфинг форм пузырей, мягкие пружины | `glass: true`, `morph_shapes: true`, `typography: rounded`, radius 22 |

Переопределение: положите `liquid-morph.json` (полная схема — см.
`config/themes/liquid-morph.json`) в `Documents/config/themes/`; файл
валидируется, битые откатываются к встроенным с предупреждением.
`accent_intensity` применяется только к Material You (приглушение насыщенности,
аппроксимация тон-палитр Material; точная схема HCT Google не копируется).

## api_id / api_hash

Свои ключи: <https://my.telegram.org/apps> → `ios/Rustgram/Telegram-Config.plist`:

```xml
<key>API_ID</key><integer>123456</integer>
<key>API_HASH</key><string>...</string>
```

AutoFix: отсутствие файла → шаблон; `API_ID = 0` → напоминание. Реальные ключи
в архив поставки не включаются (см. README).

## tg-ws-proxy

Управление: Настройки → Сеть · tg-ws-proxy. Мост поднимает **выделенный**
инстанс TDLib: подключившийся инструмент сам отправляет `setTdlibParameters`
(со своим каталогом базы) как первый запрос — это отдельная сессия, не
туннель в UI-сессию приложения. Авторизация: при заданном токене первое
сообщение сессии — `{"@type":"auth","token":"…"}`. Прокси-уровневые
сообщения: `rgwsError`, `rgwsUpstreamReconnecting`, `rgwsUpstreamRestored`.

## Что осознанно НЕ является настройкой

Декоративных контрол нет: в приложении нет звонков/push/реакций-настроек —
их нет и в настройках. Появятся функции — появятся переключатели.
