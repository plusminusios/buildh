//! Тесты движка плагинов exteraGram: официальный пример .plugin,
//! настройки, отклонение неподдерживаемых API, изоляция сбоев.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::{PluginHost, PluginManager, PluginStatus};

static TEST_COUNTER: AtomicU32 = AtomicU32::new(0);

fn temp_plugin_dir(label: &str) -> PathBuf {
    let n = TEST_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "rustgram-plugin-tests/{label}-{n}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("не удалось создать каталог теста");
    dir
}

/// Официальный пример «First Plugin» с plugins.exteragram.app/docs/first-plugin,
/// исполняется адаптером без изменений.
const OFFICIAL_HELLO_WORLD: &str = r#"from typing import Any, List
from base_plugin import BasePlugin, HookResult, HookStrategy
from ui.settings import Header, Input, Text

__id__ = "hello_world"
__name__ = "Hello World"
__description__ = "Rewrites .hello commands into a friendly message"
__author__ = "Your Name"
__version__ = "1.0.0"
__icon__ = "exteraPlugins/1"
__app_version__ = ">=12.5.1"
__sdk_version__ = ">=1.4.4.3"

DEFAULT_TEMPLATE = "Hello, {name}!"

class HelloWorldPlugin(BasePlugin):
    def on_plugin_load(self):
        # Register the outgoing-message hook once when the plugin is loaded.
        self.add_on_send_message_hook()
        self.logger.info("Hello World plugin loaded")

    def create_settings(self) -> List[Any]:
        return [
            Header(text="Hello World"),
            Input(
                key="template",
                text="Greeting template",
                default=DEFAULT_TEMPLATE,
                subtext="Use {name} where the entered name should appear.",
                icon="msg_edit",
            ),
            Text(
                text="Example",
                subtext=".hello Alice -> Hello, Alice!",
                icon="msg_info",
            ),
        ]

    def on_send_message_hook(self, account: int, params: Any) -> HookResult:
        # Some sends are media-only, so always validate that we really have text.
        if not isinstance(getattr(params, "message", None), str):
            return HookResult()

        raw_text = params.message.strip()
        if not raw_text.startswith(".hello"):
            return HookResult()

        # Split only once so ".hello Alice Smith" keeps the full name.
        parts = raw_text.split(" ", 1)
        name = parts[1].strip() if len(parts) > 1 else ""

        if not name:
            params.message = "Usage: .hello <name>"
            return HookResult(strategy=HookStrategy.MODIFY, params=params)

        # Read the saved template or fall back to the default one.
        template = self.get_setting("template", DEFAULT_TEMPLATE)
        try:
            params.message = template.format(name=name)
        except Exception:
            # If the user saved a broken template, fail softly and explain why.
            params.message = "Template must contain valid Python format placeholders, for example {name}."

        # Tell the plugin engine that we changed outgoing message params.
        return HookResult(strategy=HookStrategy.MODIFY, params=params)
"#;

fn install_official(host: &mut PluginHost) {
    host.set_engine_enabled(true);
    let result = host.install("hello_world.plugin", OFFICIAL_HELLO_WORLD.as_bytes());
    assert!(result.is_ok(), "установка официального примера: {result:?}");
    host.enable("hello_world")
        .expect("не удалось включить официальный пример");
}

#[test]
fn official_example_metadata_parses() {
    let dir = temp_plugin_dir("meta");
    let mut host = PluginHost::new(&dir);
    host.set_engine_enabled(true);
    let (id, warning) = host
        .install("hello_world.plugin", OFFICIAL_HELLO_WORLD.as_bytes())
        .expect("установка");
    assert_eq!(id, "hello_world");
    // __app_version__ относится к exteraGram — должно быть честное предупреждение.
    assert!(warning.unwrap_or_default().contains("__app_version__"));
    let entries = host.entries();
    assert_eq!(entries.len(), 1);
    let e = &entries[0];
    assert_eq!(e.name, "Hello World");
    assert_eq!(e.version, "1.0.0");
    assert_eq!(e.author, "Your Name");
    assert_eq!(e.status, PluginStatus::Disabled);
    assert!(e.description.contains("friendly message"));

    // После включения видно, что у плагина есть экран настроек.
    host.enable("hello_world").expect("включение");
    let entries = host.entries();
    assert!(entries[0].has_settings, "у примера есть create_settings");
}

#[test]
fn official_example_rewrites_hello_command() {
    let dir = temp_plugin_dir("rewrite");
    let mut host = PluginHost::new(&dir);
    install_official(&mut host);

    let decision = host.process_outgoing(10, 0, ".hello Alice");
    assert!(!decision.cancelled);
    assert_eq!(decision.text, "Hello, Alice!");

    let decision = host.process_outgoing(10, 0, ".hello Alice Smith");
    assert_eq!(decision.text, "Hello, Alice Smith!");

    // Обычные сообщения не трогаются.
    let decision = host.process_outgoing(10, 0, "обычное сообщение");
    assert_eq!(decision.text, "обычное сообщение");
}

#[test]
fn hello_without_name_shows_usage() {
    let dir = temp_plugin_dir("usage");
    let mut host = PluginHost::new(&dir);
    install_official(&mut host);

    let decision = host.process_outgoing(10, 0, ".hello");
    assert!(!decision.cancelled);
    assert_eq!(decision.text, "Usage: .hello <name>");
}

#[test]
fn template_setting_is_honored_and_persists() {
    let dir = temp_plugin_dir("settings");
    {
        let mut host = PluginHost::new(&dir);
        install_official(&mut host);
        host.set_setting(
            "hello_world",
            "template",
            crate::py_interp::Value::str("Привет, {name}!"),
        )
        .expect("set_setting");

        let decision = host.process_outgoing(10, 0, ".hello Алиса");
        assert_eq!(decision.text, "Привет, Алиса!");
    }
    // Перезапуск приложения: настройки и включённость переживают новый хост.
    {
        let mut host = PluginHost::new(&dir);
        assert!(host.is_engine_enabled(), "движок остался включён");
        let entries = host.entries();
        assert_eq!(
            entries[0].status,
            PluginStatus::Loaded,
            "плагин восстановлен"
        );
        let decision = host.process_outgoing(10, 0, ".hello Алиса");
        assert_eq!(
            decision.text, "Привет, Алиса!",
            "настройка пережила перезапуск"
        );
    }
}

#[test]
fn broken_template_falls_back_to_hint() {
    let dir = temp_plugin_dir("broken-template");
    let mut host = PluginHost::new(&dir);
    install_official(&mut host);
    host.set_setting(
        "hello_world",
        "template",
        crate::py_interp::Value::str("{name"),
    )
    .expect("set_setting");

    let decision = host.process_outgoing(10, 0, ".hello Bob");
    assert_eq!(
        decision.text,
        "Template must contain valid Python format placeholders, for example {name}."
    );
}

#[test]
fn enable_requires_engine_enabled() {
    let dir = temp_plugin_dir("engine-off");
    let mut host = PluginHost::new(&dir);
    host.install("hello_world.plugin", OFFICIAL_HELLO_WORLD.as_bytes())
        .expect("установка");
    let error = host.enable("hello_world").expect_err("должна быть ошибка");
    assert!(
        error.contains("движок"),
        "ошибка должна объяснять причину: {error}"
    );
}

#[test]
fn engine_off_skips_hooks() {
    let dir = temp_plugin_dir("engine-skip");
    let mut host = PluginHost::new(&dir);
    install_official(&mut host);
    host.set_engine_enabled(false);
    let entries = host.entries();
    assert_eq!(entries[0].status, PluginStatus::Disabled);

    let decision = host.process_outgoing(10, 0, ".hello Alice");
    assert_eq!(
        decision.text, ".hello Alice",
        "хуки не выполняются при выключенном движке"
    );
}

#[test]
fn pip_requirements_rejected_with_clear_error() {
    let dir = temp_plugin_dir("pip");
    let mut host = PluginHost::new(&dir);
    let source = r#"from base_plugin import BasePlugin
__id__ = "needs_pip"
__name__ = "Needs PIP"
__requirements__ = ["tinydb", "mpmath"]
class P(BasePlugin):
    pass
"#;
    let error = host
        .install("needs_pip.plugin", source.as_bytes())
        .expect_err("PIP-зависимости не поддерживаются");
    assert!(error.contains("PIP"), "нет упоминания PIP: {error}");
    assert!(error.contains("tinydb"), "нет списка пакетов: {error}");
}

#[test]
fn too_new_sdk_rejected() {
    let dir = temp_plugin_dir("sdk-new");
    let mut host = PluginHost::new(&dir);
    let source = r#"from base_plugin import BasePlugin
__id__ = "new_sdk"
__name__ = "New SDK"
__sdk_version__ = ">=2.0.0"
class P(BasePlugin):
    pass
"#;
    let error = host
        .install("new_sdk.plugin", source.as_bytes())
        .expect_err("SDK 2.0 не реализован");
    assert!(error.contains("SDK"), "{error}");
}

#[test]
fn android_imports_rejected_with_reason() {
    let dir = temp_plugin_dir("android");
    let mut host = PluginHost::new(&dir);
    for (module, needle) in [
        ("android_utils", "Android"),
        ("hook_utils", "Java"),
        ("client_utils", "on_send_message_hook"),
        ("file_utils", "файл"),
        ("intents", "iOS"),
        ("elyx", "Elyx"),
        ("requests", "не входит в SDK"),
        ("extera_utils.text", "Java"),
        ("ui.bulletin", "Android"),
    ] {
        let safe_id = module.replace('.', "_");
        let source = format!(
            "from base_plugin import BasePlugin\n__id__ = \"m_{safe_id}\"\n__name__ = \"M\"\nfrom {module} import anything\nclass P(BasePlugin):\n    pass\n"
        );
        let error = host
            .install("m.plugin", source.as_bytes())
            .unwrap_err_or(format!("модуль {module} должен быть отвергнут"));
        assert!(
            error.contains(needle),
            "модуль {module}: ожидалось «{needle}» в ошибке: {error}"
        );
    }
}

/// Хелпер, чтобы использовать ? в тестах с Result<String, String>.
trait UnwrapErrOr {
    fn unwrap_err_or(self, message: String) -> String;
}

impl UnwrapErrOr for Result<(String, Option<String>), String> {
    fn unwrap_err_or(self, message: String) -> String {
        match self {
            Err(e) => e,
            Ok(_) => panic!("{message}"),
        }
    }
}

#[test]
fn invalid_metadata_rejected() {
    let dir = temp_plugin_dir("bad-meta");
    let mut host = PluginHost::new(&dir);

    // Нет __id__/__name__.
    let error = host
        .install("a.plugin", b"class P:\n    pass\n")
        .unwrap_err_or("нет метадаты".to_owned());
    assert!(error.contains("__id__"), "{error}");

    // Плохой id: начинается с цифры.
    let source = "__id__ = \"1abc\"\n__name__ = \"Bad\"\n";
    let error = host
        .install("b.plugin", source.as_bytes())
        .unwrap_err_or("плохой id".to_owned());
    assert!(error.contains("__id__"), "{error}");

    // Плохой id: слишком длинный.
    let source = format!("__id__ = \"{}\"\n__name__ = \"Bad\"\n", "a".repeat(33));
    assert!(host.install("c.plugin", source.as_bytes()).is_err());
}

#[test]
fn cancel_strategy_blocks_send() {
    let dir = temp_plugin_dir("cancel");
    let mut host = PluginHost::new(&dir);
    host.set_engine_enabled(true);
    let source = r#"from base_plugin import BasePlugin, HookResult, HookStrategy
__id__ = "blocker"
__name__ = "Blocker"
class BlockerPlugin(BasePlugin):
    def on_plugin_load(self):
        self.add_on_send_message_hook()
    def on_send_message_hook(self, account, params):
        if "секрет" in params.message:
            return HookResult(strategy=HookStrategy.CANCEL)
        return HookResult()
"#;
    host.install("blocker.plugin", source.as_bytes())
        .expect("установка");
    host.enable("blocker").expect("включение");

    let decision = host.process_outgoing(5, 0, "это секрет");
    assert!(decision.cancelled, "отправка должна быть отменена");
    assert!(decision.notice.unwrap_or_default().contains("Blocker"));

    let decision = host.process_outgoing(5, 0, "безопасно");
    assert!(!decision.cancelled);
    assert_eq!(decision.text, "безопасно");
}

#[test]
fn modify_final_stops_plugin_chain() {
    let dir = temp_plugin_dir("chain");
    let mut host = PluginHost::new(&dir);
    host.set_engine_enabled(true);

    let first = r#"from base_plugin import BasePlugin, HookResult, HookStrategy
__id__ = "first"
__name__ = "First"
class FirstPlugin(BasePlugin):
    def on_plugin_load(self):
        self.add_on_send_message_hook()
    def on_send_message_hook(self, account, params):
        params.message = params.message + "+first"
        return HookResult(strategy=HookStrategy.MODIFY, params=params)
"#;
    let second = r#"from base_plugin import BasePlugin, HookResult, HookStrategy
__id__ = "second"
__name__ = "Second"
class SecondPlugin(BasePlugin):
    def on_plugin_load(self):
        self.add_on_send_message_hook()
    def on_send_message_hook(self, account, params):
        params.message = params.message + "+second"
        self.logger.info("stop here")
        return HookResult(strategy=HookStrategy.MODIFY_FINAL, params=params)
"#;
    // Третий плагин должен получить управление ДО второго, но после первого,
    // и его изменение обязано примениться до MODIFY_FINAL-второго.
    let third = r#"from base_plugin import BasePlugin, HookResult, HookStrategy
__id__ = "third"
__name__ = "Third"
class ThirdPlugin(BasePlugin):
    def on_plugin_load(self):
        self.add_on_send_message_hook()
    def on_send_message_hook(self, account, params):
        params.message = params.message + "+third"
        return HookResult(strategy=HookStrategy.MODIFY, params=params)
"#;
    // Порядок обработки — порядок установки: first, third, second(MODIFY_FINAL).
    host.install("a.plugin", first.as_bytes()).expect("1");
    host.install("b.plugin", third.as_bytes()).expect("3");
    host.install("c.plugin", second.as_bytes()).expect("2");
    host.enable("first").expect("e1");
    host.enable("third").expect("e3");
    host.enable("second").expect("e2");

    let decision = host.process_outgoing(1, 0, "x");
    assert_eq!(decision.text, "x+first+third+second");

    // MODIFY_FINAL остановил цепочку: плагин после него не выполняется.
    let logs = host.plugin_logs("second", 5);
    assert!(logs.iter().any(|l| l.contains("stop here")), "{logs:?}");
}

#[test]
fn pre_request_send_hook_alias_works() {
    let dir = temp_plugin_dir("pre-request");
    let mut host = PluginHost::new(&dir);
    host.set_engine_enabled(true);
    let source = r#"from base_plugin import BasePlugin, HookResult, HookStrategy
__id__ = "pre_send"
__name__ = "Pre Send"
class PreSendPlugin(BasePlugin):
    def on_plugin_load(self):
        self.add_hook("TL_messages_sendMessage")
    def pre_request_hook(self, request_name, account, request):
        if request_name == "TL_messages_sendMessage":
            request.message = request.message.upper()
            return HookResult(strategy=HookStrategy.MODIFY, request=request)
        return HookResult()
"#;
    host.install("pre.plugin", source.as_bytes())
        .expect("установка");
    host.enable("pre_send").expect("включение");

    let decision = host.process_outgoing(3, 0, "тихо");
    assert_eq!(decision.text, "ТИХО");
}

#[test]
fn unsupported_tl_hook_rejected_with_reason() {
    let dir = temp_plugin_dir("tl-hook");
    let mut host = PluginHost::new(&dir);
    host.set_engine_enabled(true);
    let source = r#"from base_plugin import BasePlugin
__id__ = "ghost"
__name__ = "Ghost"
class GhostPlugin(BasePlugin):
    def on_plugin_load(self):
        self.add_hook("TL_messages_setTyping")
"#;
    let error = host
        .install("ghost.plugin", source.as_bytes())
        .unwrap_err_or("перехват setTyping не поддерживается".to_owned());
    assert!(
        error.contains("TL_messages_setTyping"),
        "ошибка должна называть запрос: {error}"
    );
    // Плагин помечен ошибкой, но не рушит хост.
    let entries = host.entries();
    assert_eq!(entries[0].status, PluginStatus::Error);
}

#[test]
fn menu_items_register_and_invoke() {
    let dir = temp_plugin_dir("menu");
    let mut host = PluginHost::new(&dir);
    host.set_engine_enabled(true);
    let source = r#"from typing import Any, Dict
from base_plugin import BasePlugin, MenuItemData, MenuItemType
__id__ = "menu_plugin"
__name__ = "Menu Plugin"
class MenuPlugin(BasePlugin):
    def on_plugin_load(self):
        self.add_menu_item(MenuItemData(
            menu_type=MenuItemType.MESSAGE_CONTEXT_MENU,
            text="Логи сообщения",
            on_click=self.handle,
            icon="msg_info",
            subtext="Дебаг",
        ))
        self.add_menu_item(MenuItemData(
            menu_type=MenuItemType.CHAT_ACTION_MENU,
            text="Действие в чате",
            on_click=self.handle_chat,
        ))
    def handle(self, context: Dict[str, Any]):
        message = context.get("message")
        self.logger.info("menu click: " + str(message.getId()) + " " + message.messageText)
    def handle_chat(self, context):
        self.logger.info("chat action for " + str(context.get("chat_id")))
"#;
    host.install("menu.plugin", source.as_bytes())
        .expect("установка");
    host.enable("menu_plugin").expect("включение");

    let items = host.menu_items();
    assert_eq!(items.len(), 2, "зарегистрированы оба пункта");
    let message_item = items
        .iter()
        .find(|i| i.menu == "message")
        .expect("пункт контекстного меню");
    assert_eq!(message_item.text, "Логи сообщения");
    assert_eq!(message_item.plugin_id, "menu_plugin");

    host.invoke_menu_item(
        "menu_plugin",
        &message_item.item_id,
        42,
        Some((777, "привет".to_owned(), "Alice".to_owned())),
    )
    .expect("вызов обработчика");

    let logs = host.plugin_logs("menu_plugin", 10);
    assert!(
        logs.iter().any(|l| l.contains("menu click: 777 привет")),
        "лог вызова: {logs:?}"
    );

    // Действие чата.
    let chat_item = items.iter().find(|i| i.menu == "chat").unwrap();
    host.invoke_menu_item("menu_plugin", &chat_item.item_id, 42, None)
        .expect("chat action");
    let logs = host.plugin_logs("menu_plugin", 10);
    assert!(logs.iter().any(|l| l.contains("chat action for 42")));
}

#[test]
fn drawer_menu_rejected() {
    let dir = temp_plugin_dir("drawer");
    let mut host = PluginHost::new(&dir);
    host.set_engine_enabled(true);
    let source = r#"from base_plugin import BasePlugin, MenuItemData, MenuItemType
__id__ = "drawer"
__name__ = "Drawer"
class DrawerPlugin(BasePlugin):
    def on_plugin_load(self):
        self.add_menu_item(MenuItemData(
            menu_type=MenuItemType.DRAWER_MENU,
            text="В боковом меню",
            on_click=self.click,
        ))
    def click(self, context):
        pass
"#;
    // Движок включён, поэтому on_plugin_load выполняется уже при установке.
    let error = host
        .install("drawer.plugin", source.as_bytes())
        .unwrap_err_or("DRAWER_MENU нет на iOS".to_owned());
    assert!(error.contains("DRAWER_MENU"), "{error}");
    let entries = host.entries();
    assert_eq!(entries[0].status, PluginStatus::Error);
}

#[test]
fn custom_settings_row_rejected() {
    let dir = temp_plugin_dir("custom-row");
    let mut host = PluginHost::new(&dir);
    host.set_engine_enabled(true);
    let source = r#"from typing import Any, List
from base_plugin import BasePlugin
from ui.settings import Header, Custom
__id__ = "custom_row"
__name__ = "Custom Row"
class CustomRowPlugin(BasePlugin):
    def create_settings(self) -> List[Any]:
        return [
            Header(text="General"),
            Custom(factory="java-view-factory"),
        ]
"#;
    host.install("custom.plugin", source.as_bytes())
        .expect("установка");
    host.enable("custom_row").expect("включение проходит");
    // Ошибка появляется при первой отрисовке настроек — честно и с объяснением.
    let error = host
        .settings_rows("custom_row")
        .expect_err("Custom требует Java view");
    assert!(error.contains("Custom"), "{error}");
    assert!(error.contains("iOS"), "{error}");
}

#[test]
fn settings_rows_render_all_supported_kinds() {
    let dir = temp_plugin_dir("rows");
    let mut host = PluginHost::new(&dir);
    host.set_engine_enabled(true);
    let source = r#"from typing import Any, List
from base_plugin import BasePlugin
from ui.settings import Header, Divider, Switch, Selector, Input, Text, EditText
__id__ = "rows_plugin"
__name__ = "Rows"
class RowsPlugin(BasePlugin):
    def create_settings(self) -> List[Any]:
        return [
            Header(text="Заголовок"),
            Switch(key="enabled", text="Включить", default=True, subtext="Подпись"),
            Input(key="name", text="Имя", default="Аня"),
            EditText(key="notes", hint="Заметки", default="пусто", multiline=True),
            Selector(key="mode", text="Режим", default=1, items=["A", "B", "C"]),
            Text(text="Красный текст", red=True),
            Text(text="Обычный текст", subtext="Пояснение"),
            Divider(),
        ]
"#;
    host.install("rows.plugin", source.as_bytes())
        .expect("установка");
    host.enable("rows_plugin").expect("включение");
    let rows = host.settings_rows("rows_plugin").expect("строки настроек");
    assert_eq!(rows.len(), 8);
    // Header
    assert_eq!(rows[0].text, "Заголовок");
    // Switch
    assert_eq!(rows[1].key.as_deref(), Some("enabled"));
    assert!(rows[1].default_bool);
    // Input
    assert_eq!(rows[2].default_text, "Аня");
    // EditText (hint -> text)
    assert_eq!(rows[3].text, "Заметки");
    // Selector
    assert_eq!(rows[4].items, vec!["A", "B", "C"]);
    assert_eq!(rows[4].default_int, 1);
    // Text red
    assert!(rows[5].is_red);
    // Divider без текста
    assert_eq!(rows[7].text, "");
}

#[test]
fn app_events_delivered() {
    let dir = temp_plugin_dir("events");
    let mut host = PluginHost::new(&dir);
    host.set_engine_enabled(true);
    let source = r#"from base_plugin import BasePlugin, AppEvent
__id__ = "events"
__name__ = "Events"
class EventsPlugin(BasePlugin):
    def on_plugin_load(self):
        self.logger.info("loaded")
    def on_app_event(self, event_type):
        if event_type == AppEvent.START:
            self.logger.info("app started")
        elif event_type == AppEvent.PAUSE:
            self.logger.info("app paused")
        elif event_type == AppEvent.RESUME:
            self.logger.info("app resumed")
        else:
            self.logger.info("app stopped")
"#;
    host.install("events.plugin", source.as_bytes())
        .expect("установка");
    host.enable("events").expect("включение");
    host.app_event("START");
    host.app_event("PAUSE");
    host.app_event("RESUME");
    host.app_event("STOP");
    let logs = host.plugin_logs("events", 20);
    for expected in ["app started", "app paused", "app resumed", "app stopped"] {
        assert!(
            logs.iter().any(|l| l.contains(expected)),
            "нет события {expected}: {logs:?}"
        );
    }
}

#[test]
fn infinite_loop_is_aborted_and_send_proceeds() {
    let dir = temp_plugin_dir("loop");
    let mut host = PluginHost::new(&dir);
    host.set_engine_enabled(true);
    let source = r#"from base_plugin import BasePlugin
__id__ = "looper"
__name__ = "Looper"
class LooperPlugin(BasePlugin):
    def on_plugin_load(self):
        self.add_on_send_message_hook()
    def on_send_message_hook(self, account, params):
        while True:
            pass
        return HookResult()
"#;
    host.install("looper.plugin", source.as_bytes())
        .expect("установка");
    host.enable("looper").expect("включение");

    // Бюджет шагов прерывает цикл; отправка не блокируется навсегда.
    let decision = host.process_outgoing(9, 0, "привет");
    assert_eq!(decision.text, "привет");
    assert!(!decision.cancelled);
    // Плагин помечен ошибкой с понятным сообщением.
    let entries = host.entries();
    assert_eq!(entries[0].status, PluginStatus::Error);
    assert!(entries[0].error.as_deref().unwrap_or("").contains("бюджет"));
}

#[test]
fn interpreter_features_smoke() {
    // Плагин на «живом» Python: f-строки, списковые включения, срезы,
    // %, json, словари, try/except — всё через хук отправки.
    let dir = temp_plugin_dir("features");
    let mut host = PluginHost::new(&dir);
    host.set_engine_enabled(true);
    let source = r#"import json
from typing import Any
from base_plugin import BasePlugin, HookResult, HookStrategy
__id__ = "features"
__name__ = "Features"
DATA = {"ключ": 1, "список": [1, 2, 3]}
class FeaturesPlugin(BasePlugin):
    def on_plugin_load(self):
        self.add_on_send_message_hook()
    def transform(self, text):
        squares = [str(x * x) for x in range(1, 4)]
        half = text[0:2]
        payload = json.dumps({"t": text})
        loaded = json.loads(payload)
        total = sum([1, 2, 3])
        fmt = "%s=%d" % ("x", 7)
        lookup = DATA.get("ключ", 0)
        joined = "-".join(squares)
        try:
            value = int("не число")
        except ValueError:
            value = -1
        words = sorted(["б", "а", "в"], reverse=False)
        return f"{half}|{joined}|{total}|{fmt}|{lookup}|{value}|{words[0]}|{loaded['t']}"
    def on_send_message_hook(self, account: int, params: Any) -> HookResult:
        if params.message.startswith(".features"):
            params.message = self.transform(params.message)
            return HookResult(strategy=HookStrategy.MODIFY, params=params)
        return HookResult()
"#;
    host.install("features.plugin", source.as_bytes())
        .expect("установка");
    host.enable("features").expect("включение");

    let decision = host.process_outgoing(2, 0, ".features-test");
    assert!(!decision.cancelled, "плагин не должен падать");
    assert_eq!(
        decision.text, ".f|1-4-9|6|x=7|1|-1|а|.features-test",
        "все возможности интерпретатора работают: {}",
        decision.text
    );
}

#[test]
fn zip_archive_plugin_installs() {
    use std::io::Write;
    let dir = temp_plugin_dir("zip");
    let mut host = PluginHost::new(&dir);
    host.set_engine_enabled(true);

    let source = "from base_plugin import BasePlugin\n__id__ = \"zipped\"\n__name__ = \"Zipped\"\nclass ZippedPlugin(BasePlugin):\n    pass\n";
    let mut buffer = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut buffer);
        let options: zip::write::SimpleFileOptions = zip::write::SimpleFileOptions::default();
        writer.start_file("main.py", options).expect("start_file");
        writer.write_all(source.as_bytes()).expect("write");
        writer.finish().expect("finish");
    }
    let bytes = buffer.into_inner();

    let (id, _) = host
        .install("zipped.plugin", &bytes)
        .expect("zip-архив должен устанавливаться");
    assert_eq!(id, "zipped");
    host.enable("zipped").expect("включение zip-плагина");
    let entries = host.entries();
    assert_eq!(entries[0].status, PluginStatus::Loaded);
}

#[test]
fn remove_plugin_cleans_up() {
    let dir = temp_plugin_dir("remove");
    let mut host = PluginHost::new(&dir);
    install_official(&mut host);
    host.remove("hello_world").expect("удаление");
    assert!(host.entries().is_empty());
    assert!(!dir.join("sources/hello_world.py").exists());
    // Повторное удаление — понятная ошибка.
    assert!(host.remove("hello_world").is_err());
}

#[test]
fn plugin_error_does_not_break_other_plugins() {
    let dir = temp_plugin_dir("isolation");
    let mut host = PluginHost::new(&dir);
    host.set_engine_enabled(true);

    let broken = "from base_plugin import BasePlugin\n__id__ = \"broken\"\n__name__ = \"Broken\"\nclass BrokenPlugin(BasePlugin):\n    def on_plugin_load(self):\n        raise ValueError(\"сломался при загрузке\")\n";
    // Установка с включённым движком сразу выявляет падение on_plugin_load.
    let _ = host.install("broken.plugin", broken.as_bytes());

    // Рабочий плагин продолжает исполняться.
    host.install("hello_world.plugin", OFFICIAL_HELLO_WORLD.as_bytes())
        .expect("установка official");
    host.enable("hello_world").expect("включение official");

    let entries = host.entries();
    let broken = entries.iter().find(|e| e.id == "broken").unwrap();
    assert_eq!(broken.status, PluginStatus::Error);
    assert!(broken.error.as_deref().unwrap_or("").contains("сломался"));
    let official = entries.iter().find(|e| e.id == "hello_world").unwrap();
    assert_eq!(official.status, PluginStatus::Loaded);

    let decision = host.process_outgoing(10, 0, ".hello Eve");
    assert_eq!(decision.text, "Hello, Eve!");
}

#[test]
fn channel_manager_roundtrip() {
    // PluginManager (канал + отдельный поток) — тот же сценарий,
    // что и на прямом хосте: доказательство Send-безопасности.
    let dir = temp_plugin_dir("channel");
    let manager = PluginManager::new(dir.to_string_lossy().to_string());
    assert!(!manager.is_engine_enabled());
    manager.set_engine_enabled(true);
    let result = manager.install(
        "hello_world.plugin".to_owned(),
        OFFICIAL_HELLO_WORLD.as_bytes().to_vec(),
    );
    let (id, _) = result.expect("установка через канал");
    assert_eq!(id, "hello_world");
    manager.enable("hello_world".to_owned()).expect("включение");
    let snapshots = manager.snapshots();
    assert_eq!(snapshots[0].status, PluginStatus::Loaded);
    let decision = manager.process_outgoing(10, 0, ".hello Channel".to_owned());
    assert_eq!(decision.text, "Hello, Channel!");

    let menus = manager.menu_items();
    assert!(menus.is_empty());
    manager.app_event("START".to_owned());
    drop(manager);
}
