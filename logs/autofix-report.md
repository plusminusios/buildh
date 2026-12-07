# AutoFix — отчёт

- Корень проекта: `/home/plus_minus/rustgram-ios-merged`
- Режим: исправление (--fix)
- Время: 1796652659

| Проверка | Результат |
| --- | --- |
| cargo workspace | OK |
| версии крейтов | OK |
| config/default/app.json | инфо: схема v2; тема liquid-morph; ws-proxy выкл |
| config/themes | инфо: 3 встроенные темы; файлов-переопределений: 3 |
| config/network/ws-proxy.json | OK |
| биндинги UniFFI | OK |
| права скриптов | OK |
| синтаксис скриптов | инфо: 9 скриптов, синтаксис ок |
| каталоги | OK |
| api_id/api_hash | ТРЕБУЕТ ВНИМАНИЯ: api_id не заполнен: получите свои ключи на https://my.telegram.org/apps и впишите в ios/Rustgram/Telegram-Config.plist |
| vendor/td (TDLib) | инфо: TDLib 1.8.71 в вендоре |

## Что нужно решить человеку

- **api_id/api_hash**: api_id не заполнен: получите свои ключи на https://my.telegram.org/apps и впишите в ios/Rustgram/Telegram-Config.plist
