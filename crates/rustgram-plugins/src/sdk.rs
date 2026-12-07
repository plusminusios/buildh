//! Shim SDK плагинов exteraGram: то подмножество API, которое Rustgram
//! честно умеет исполнять на iOS. Остальные модули и классы отклоняются
//! с понятной ошибкой, а не притворяются совместимыми.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use super::py_interp::{Interp, PyClass, PyException, PyInstance, Value, find_method};

/// Версия SDK, которую реализует этот shim (см. plugins.exteragram.app).
pub const SDK_VERSION: &str = "1.4.4.3";

// ---------------------------------------------------------------------------
// Контекст плагина
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum HookStrategyKind {
    Default,
    Cancel,
    Modify,
    ModifyFinal,
}

impl HookStrategyKind {
    fn name(&self) -> &'static str {
        match self {
            HookStrategyKind::Default => "DEFAULT",
            HookStrategyKind::Cancel => "CANCEL",
            HookStrategyKind::Modify => "MODIFY",
            HookStrategyKind::ModifyFinal => "MODIFY_FINAL",
        }
    }
}

#[derive(Clone)]
pub struct MenuItemRuntime {
    pub plugin_id: String,
    pub item_id: String,
    /// "message" | "chat" — какое меню iOS показывает.
    pub menu: String,
    pub text: String,
    pub subtext: Option<String>,
    pub icon: Option<String>,
    pub on_click: Value,
}

/// Живое состояние одного плагина: настройки, хуки, меню, журнал.
pub struct SdkCtx {
    pub plugin_id: String,
    pub plugin_name: String,
    pub settings: HashMap<String, Value>,
    /// Изменённые настройки нужно сохранить на диск.
    pub settings_dirty: bool,
    /// Зарегистрирован ли хук on_send_message_hook (через
    /// add_on_send_message_hook или add_hook("TL_messages_sendMessage")).
    pub send_hook: bool,
    /// Зарегистрирован ли pre_request_hook для sendMessage.
    pub pre_request_send: bool,
    pub menu_items: Vec<MenuItemRuntime>,
    pub logs: VecDeque<String>,
    pub warnings: Vec<String>,
}

impl SdkCtx {
    pub fn new(plugin_id: &str, plugin_name: &str, settings: HashMap<String, Value>) -> Self {
        Self {
            plugin_id: plugin_id.to_owned(),
            plugin_name: plugin_name.to_owned(),
            settings,
            settings_dirty: false,
            send_hook: false,
            pre_request_send: false,
            menu_items: Vec::new(),
            logs: VecDeque::new(),
            warnings: Vec::new(),
        }
    }

    pub fn log(&mut self, level: &str, message: &str) {
        let line = format!("[{level}] {message}");
        self.logs.push_back(line.clone());
        while self.logs.len() > 300 {
            self.logs.pop_front();
        }
    }
}

// ---------------------------------------------------------------------------
// Нативные объекты
// ---------------------------------------------------------------------------

pub enum Native {
    None,
    /// Встроенная функция (len, str, range...).
    Builtin(&'static str),
    /// Модуль: имя + экспортируемые имена.
    Module {
        name: String,
        exports: HashMap<String, Value>,
    },
    /// Маркер typing (Any, List, ...). Подпись List[Any] допустима.
    Typing(String),
    /// Параметры отправки сообщения для on_send_message_hook.
    Params {
        message: RefCell<String>,
        chat_id: i64,
        topic_id: i32,
        reply_to_message_id: RefCell<i64>,
    },
    /// Результат хука.
    HookResult {
        strategy: RefCell<HookStrategyKind>,
        params: RefCell<Option<Value>>,
        // Другие поля (request/response/update/updates) не поддерживаются —
        // см. native_set_attr.
    },
    /// Элемент enum'а (HookStrategy.MODIFY, AppEvent.START...).
    EnumMember {
        class: String,
        name: String,
    },
    /// Класс enum'а: атрибуты возвращают EnumMember.
    EnumClass {
        class: String,
        members: &'static [&'static str],
    },
    /// Строка настроек, созданная в create_settings.
    Row(RowData),
    /// Данные MenuItemData до регистрации через add_menu_item.
    MenuItemData {
        menu: String,
        text: String,
        subtext: Option<String>,
        icon: Option<String>,
        on_click: Value,
        item_id: Option<String>,
    },
    /// Сообщение для контекста меню.
    MessageCtx {
        chat_id: i64,
        message_id: i64,
        text: String,
        sender_name: String,
    },
    /// Логгер плагина: self.logger.
    Logger,
    /// Функции модуля json.
    JsonModule,
    /// Нативный метод плагина, доступный через атрибут (getName).
    PluginMethod(String),
}

#[derive(Clone, Debug)]
pub struct RowData {
    pub kind: RowKind,
    pub key: Option<String>,
    pub text: String,
    pub subtext: Option<String>,
    pub icon: Option<String>,
    pub default_bool: bool,
    pub default_int: i64,
    pub default_text: String,
    pub items: Vec<String>,
    pub is_red: bool,
    pub is_accent: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RowKind {
    Header,
    Divider,
    Switch,
    Input,
    EditText,
    Selector,
    Text,
}

pub fn native_repr(n: &Native) -> String {
    match n {
        Native::None => "None".to_owned(),
        Native::Builtin(name) => format!("<built-in function {name}>"),
        Native::Module { name, .. } => format!("<module '{name}'>"),
        Native::Typing(name) => format!("typing.{name}"),
        Native::Params { .. } => "<sendMessage params>".to_owned(),
        Native::HookResult { .. } => "<HookResult>".to_owned(),
        Native::EnumMember { class, name } => format!("{class}.{name}"),
        Native::EnumClass { class, .. } => format!("<class '{class}'>"),
        Native::Row(row) => format!("<settings row {:?}>", row.kind),
        Native::MenuItemData { .. } => "<MenuItemData>".to_owned(),
        Native::MessageCtx { .. } => "<message>".to_owned(),
        Native::Logger => "<logger>".to_owned(),
        Native::JsonModule => "<module 'json'>".to_owned(),
        Native::PluginMethod(name) => format!("<bound method {name}>"),
    }
}

pub fn native_to_string(n: &Native) -> Result<String, PyException> {
    Ok(match n {
        Native::None => "None".to_owned(),
        Native::EnumMember { name, .. } => format!("{}.{}", "Enum", name),
        other => native_repr(other),
    })
}

pub fn native_eq(a: &Native, b: &Native) -> bool {
    match (a, b) {
        (Native::None, Native::None) => true,
        (
            Native::EnumMember {
                class: c1,
                name: n1,
            },
            Native::EnumMember {
                class: c2,
                name: n2,
            },
        ) => c1 == c2 && n1 == n2,
        (Native::Row(a), Native::Row(b)) => a.kind == b.kind && a.text == b.text && a.key == b.key,
        _ => std::ptr::eq(a as *const Native, b as *const Native),
    }
}

pub fn native_len(n: &Native) -> Result<i64, PyException> {
    Err(PyException::new(
        "TypeError",
        format!("len() неприменим к {}", native_repr(n)),
    ))
}

pub fn native_iterate(_n: &Native) -> Result<Vec<Value>, PyException> {
    Err(PyException::new("TypeError", "объект не итерируем"))
}

pub fn native_subscript(n: &Native, key: &Value) -> Result<Value, PyException> {
    let _ = (n, key);
    Err(PyException::new(
        "TypeError",
        "объект не поддерживает индексацию",
    ))
}

// ---------------------------------------------------------------------------
// Модули SDK
// ---------------------------------------------------------------------------

/// Загружает модуль по имени. Разрешены только модули, совместимые с iOS;
/// остальные дают понятную ошибку на этапе загрузки плагина.
pub fn load_module(_interp: &mut Interp, name: &str) -> Result<Value, PyException> {
    let exports: Vec<(&str, Value)> = match name {
        "base_plugin" => vec![
            ("BasePlugin", base_plugin_class()),
            (
                "HookResult",
                Value::Native(Rc::new(RefCell::new(Native::EnumClass {
                    class: "__constructor__".to_owned(),
                    members: &[],
                }))),
            ),
            (
                "HookStrategy",
                Value::Native(Rc::new(RefCell::new(Native::EnumClass {
                    class: "HookStrategy".to_owned(),
                    members: &["DEFAULT", "CANCEL", "MODIFY", "MODIFY_FINAL"],
                }))),
            ),
            (
                "AppEvent",
                Value::Native(Rc::new(RefCell::new(Native::EnumClass {
                    class: "AppEvent".to_owned(),
                    members: &["START", "STOP", "PAUSE", "RESUME"],
                }))),
            ),
            (
                "MenuItemType",
                Value::Native(Rc::new(RefCell::new(Native::EnumClass {
                    class: "MenuItemType".to_owned(),
                    members: &[
                        "MESSAGE_CONTEXT_MENU",
                        "CHAT_ACTION_MENU",
                        "DRAWER_MENU",
                        "MAIN_MENU",
                        "PROFILE_ACTION_MENU",
                    ],
                }))),
            ),
            ("MenuItemData", constructor_native("__menu_item_data__")),
        ],
        "ui.settings" => vec![
            ("Header", constructor_native("__row_header__")),
            ("Divider", constructor_native("__row_divider__")),
            ("Switch", constructor_native("__row_switch__")),
            ("Selector", constructor_native("__row_selector__")),
            ("Input", constructor_native("__row_input__")),
            ("Text", constructor_native("__row_text__")),
            ("EditText", constructor_native("__row_edittext__")),
            ("Custom", constructor_native("__row_custom__")),
        ],
        "typing" => typing_exports(),
        "json" => json_exports(),
        "__future__" => vec![],
        "android_utils" | "android" => {
            return Err(unsupported_module(
                name,
                "модуль работает с Android UI-потоком и Java-классами; на iOS Java недоступна",
            ));
        }
        "hook_utils" => {
            return Err(unsupported_module(
                name,
                "рефлексия по Java-классам недоступна на iOS",
            ));
        }
        "client_utils" => {
            return Err(unsupported_module(
                name,
                "модуль работает с внутренними контроллерами Java-клиента; используйте хук on_send_message_hook",
            ));
        }
        "file_utils" => {
            return Err(unsupported_module(
                name,
                "прямой доступ к файловой системе запрещён песочницей плагинов iOS; настройки храните через set_setting",
            ));
        }
        "intents" => {
            return Err(unsupported_module(
                name,
                "Android Intent'ы не существуют на iOS",
            ));
        }
        "elyx" => {
            return Err(unsupported_module(
                name,
                "структурированные Elyx-архивы не поддерживаются; используйте одиночный .plugin/.py файл",
            ));
        }
        other => {
            return match module_rejection_reason(other) {
                Some(why) => Err(unsupported_module(other, why)),
                None => Ok(Value::Native(Rc::new(RefCell::new(Native::Module {
                    name: other.to_owned(),
                    exports: HashMap::new(),
                })))),
            };
        }
    };
    let mut map = HashMap::new();
    for (name, value) in exports {
        map.insert(name.to_owned(), value);
    }
    Ok(Value::Native(Rc::new(RefCell::new(Native::Module {
        name: name.to_owned(),
        exports: map,
    }))))
}

/// Экспортирует имена для `from module import ...`.
pub fn module_exports(
    _interp: &mut Interp,
    module: &str,
    module_value: &Value,
) -> Result<Vec<(String, Value)>, PyException> {
    match module_value {
        Value::Native(n) => match &*n.borrow() {
            Native::Module { exports, .. } => Ok(exports
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()),
            _ => Err(PyException::new(
                "ImportError",
                format!("модуль {module} недоступен"),
            )),
        },
        _ => Err(PyException::new(
            "ImportError",
            format!("модуль {module} недоступен"),
        )),
    }
}

fn unsupported_module(name: &str, why: &str) -> PyException {
    PyException::unsupported_api(format!(
        "плагин импортирует модуль `{name}`, который не поддерживается на iOS: {why}"
    ))
}

/// Единое объяснение, почему модуль SDK недоступен на iOS.
/// Используется и при ранней проверке импортов, и в load_module.
pub fn module_rejection_reason(path: &str) -> Option<&'static str> {
    // Разрешённые модули проверяются до префиксов: ui.settings — можно,
    // а остальные ui.* — нельзя.
    if matches!(
        path,
        "base_plugin" | "ui.settings" | "typing" | "json" | "__future__"
    ) {
        return None;
    }
    let why = if path.starts_with("android")
        || path.starts_with("java")
        || path.starts_with("com.")
        || path.starts_with("org.")
    {
        "обращается к Android/Java API, которого нет на iOS"
    } else if path == "hook_utils" || path.starts_with("extera_utils") {
        "использует рефлексию Java-классов, недоступную на iOS"
    } else if path == "client_utils" {
        "работает с внутренними контроллерами Java-клиента; используйте хук on_send_message_hook"
    } else if path == "file_utils" {
        "требует прямой доступ к файловой системе, запрещённый песочницей плагинов; настройки храните через set_setting"
    } else if path == "intents" {
        "Android Intent'ы не существуют на iOS"
    } else if path == "elyx" {
        "структурированные Elyx-архивы не поддерживаются; используйте одиночный .plugin/.py файл"
    } else if path.starts_with("ui.") {
        "модуль работает с Android UI и не поддерживается на iOS"
    } else {
        "не входит в SDK, реализованный в Rustgram (доступны: base_plugin, ui.settings, typing, json)"
    };
    Some(why)
}

fn constructor_native(tag: &'static str) -> Value {
    Value::Native(Rc::new(RefCell::new(Native::EnumClass {
        class: tag.to_owned(),
        members: &[],
    })))
}

fn typing_exports() -> Vec<(&'static str, Value)> {
    let names = [
        "Any", "List", "Dict", "Optional", "Callable", "Union", "Tuple", "Set", "Type", "Iterable",
        "Sequence", "Mapping", "Final", "ClassVar",
    ];
    names
        .iter()
        .map(|n| {
            (
                *n,
                Value::Native(Rc::new(RefCell::new(Native::Typing(n.to_string())))),
            )
        })
        .collect()
}

fn json_exports() -> Vec<(&'static str, Value)> {
    let make = |name: &'static str| Value::Method {
        obj: Box::new(Value::Native(Rc::new(RefCell::new(Native::JsonModule)))),
        name: name.to_owned(),
    };
    vec![("dumps", make("dumps")), ("loads", make("loads"))]
}

pub fn base_plugin_class() -> Value {
    Value::Class(Rc::new(PyClass {
        name: "BasePlugin".to_owned(),
        bases: Vec::new(),
        methods: HashMap::new(),
        plugin_base: true,
        exception: false,
    }))
}

// ---------------------------------------------------------------------------
// Атрибуты и вызовы
// ---------------------------------------------------------------------------

pub fn native_get_attr(interp: &mut Interp, n: &Native, attr: &str) -> Result<Value, PyException> {
    let _ = interp;
    Ok(match n {
        Native::Module { exports, .. } => exports
            .get(attr)
            .cloned()
            .ok_or_else(|| PyException::new("ImportError", format!("в модуле нет имени {attr}")))?,
        Native::EnumClass { class, members } => {
            if members.contains(&attr) {
                Value::Native(Rc::new(RefCell::new(Native::EnumMember {
                    class: class.clone(),
                    name: attr.to_owned(),
                })))
            } else {
                return Err(PyException::new(
                    "AttributeError",
                    format!("у {class} нет значения {attr}"),
                ));
            }
        }
        Native::EnumMember { .. } | Native::Typing(_) => {
            return Err(PyException::new(
                "AttributeError",
                format!("нет атрибута {attr}"),
            ));
        }
        Native::Logger => {
            const LOG_METHODS: &[&str] = &[
                "info",
                "debug",
                "warning",
                "warn",
                "error",
                "exception",
                "dump",
            ];
            if LOG_METHODS.contains(&attr) {
                return Ok(Value::Method {
                    obj: Box::new(Value::Native(Rc::new(RefCell::new(Native::Logger)))),
                    name: attr.to_owned(),
                });
            }
            return Err(PyException::new(
                "AttributeError",
                format!("у логгера нет метода «{attr}»"),
            ));
        }
        Native::JsonModule => {
            return Err(PyException::new(
                "AttributeError",
                "у модуля json есть только функции dumps и loads",
            ));
        }
        Native::Params { message, .. } => match attr {
            "message" => Value::str(message.borrow().clone()),
            other => {
                return Err(PyException::new(
                    "AttributeError",
                    format!("у параметров sendMessage нет поля «{other}» (доступно message)"),
                ));
            }
        },
        Native::HookResult { strategy, params } => match attr {
            "strategy" => Value::Native(Rc::new(RefCell::new(Native::EnumMember {
                class: "HookStrategy".to_owned(),
                name: strategy.borrow().name().to_owned(),
            }))),
            "params" | "request" => params.borrow().clone().unwrap_or(Value::None),
            other => {
                return Err(PyException::new(
                    "AttributeError",
                    format!("у HookResult нет поля «{other}» (доступны strategy, params, request)"),
                ));
            }
        },
        Native::Row(row) => match attr {
            "key" => row.key.clone().map(Value::str).unwrap_or(Value::None),
            "text" => Value::str(row.text.clone()),
            other => {
                return Err(PyException::new(
                    "AttributeError",
                    format!("у строки настроек нет поля {other}"),
                ));
            }
        },
        Native::MessageCtx {
            chat_id,
            message_id,
            text,
            sender_name,
        } => match attr {
            "chat_id" => Value::Int(*chat_id),
            "messageText" | "text" => Value::str(text.clone()),
            "sender_name" => Value::str(sender_name.clone()),
            "message_id" => Value::Int(*message_id),
            "getId" => Value::Method {
                obj: Box::new(Value::Native(Rc::new(RefCell::new(Native::MessageCtx {
                    chat_id: *chat_id,
                    message_id: *message_id,
                    text: text.clone(),
                    sender_name: sender_name.clone(),
                })))),
                name: "getId".to_owned(),
            },
            other => {
                return Err(PyException::new(
                    "AttributeError",
                    format!(
                        "у объекта сообщения нет поля «{other}» (доступны chat_id, messageText, getId, sender_name)"
                    ),
                ));
            }
        },
        Native::MenuItemData { .. }
        | Native::Builtin(_)
        | Native::None
        | Native::PluginMethod(_) => {
            return Err(PyException::new(
                "AttributeError",
                format!("нет атрибута {attr}"),
            ));
        }
    })
}

pub fn native_set_attr(n: &Native, attr: &str, value: Value) -> Result<(), PyException> {
    match n {
        Native::Params {
            message,
            reply_to_message_id,
            ..
        } => match attr {
            "message" => {
                *message.borrow_mut() = value.to_string_value()?;
                Ok(())
            }
            "reply_to_message_id" => {
                *reply_to_message_id.borrow_mut() = int_arg(&value, "reply_to_message_id")?;
                Ok(())
            }
            other => Err(PyException::new(
                "AttributeError",
                format!(
                    "у параметров sendMessage нет изменяемого поля «{other}» (доступно message)"
                ),
            )),
        },
        Native::HookResult { strategy, params } => match attr {
            "strategy" => {
                let kind = match &value {
                    Value::Native(n) => match &*n.borrow() {
                        Native::EnumMember { class, name } if class == "HookStrategy" => {
                            match name.as_str() {
                                "DEFAULT" => HookStrategyKind::Default,
                                "CANCEL" => HookStrategyKind::Cancel,
                                "MODIFY" => HookStrategyKind::Modify,
                                "MODIFY_FINAL" => HookStrategyKind::ModifyFinal,
                                _ => HookStrategyKind::Default,
                            }
                        }
                        _ => HookStrategyKind::Default,
                    },
                    _ => HookStrategyKind::Default,
                };
                *strategy.borrow_mut() = kind;
                Ok(())
            }
            "params" | "request" => {
                *params.borrow_mut() = Some(value);
                Ok(())
            }
            other => Err(PyException::unsupported_api(format!(
                "HookResult.{other} относится к перехвату TL-апдейтов, который Rustgram не поддерживает (доступны strategy, params, request)"
            ))),
        },
        _ => Err(PyException::new(
            "AttributeError",
            format!("нельзя записать атрибут {attr}"),
        )),
    }
}

fn int_arg(v: &Value, field: &str) -> Result<i64, PyException> {
    match v {
        Value::Int(i) => Ok(*i),
        Value::Bool(b) => Ok(*b as i64),
        other => Err(PyException::new(
            "TypeError",
            format!("{field} должен быть числом, получено {}", other.repr()),
        )),
    }
}

/// Атрибуты встроенного класса (BasePlugin, исключения, typing-маркеры).
pub fn builtin_class_attr(class: &Rc<PyClass>, attr: &str) -> Result<Value, PyException> {
    if class.plugin_base && attr == "logger" {
        return Ok(Value::Native(Rc::new(RefCell::new(Native::Logger))));
    }
    Err(PyException::new(
        "AttributeError",
        format!("у класса {} нет атрибута {attr}", class.name),
    ))
}

/// Атрибут, доступный экземпляру плагина (self.*).
pub fn plugin_base_attr(
    sdk: &Rc<RefCell<SdkCtx>>,
    inst: &Rc<PyInstance>,
    attr: &str,
) -> Result<Value, PyException> {
    match attr {
        "logger" => Ok(Value::Native(Rc::new(RefCell::new(Native::Logger)))),
        "id" | "plugin_id" => Ok(Value::str(sdk.borrow().plugin_id.clone())),
        "getName" => Ok(Value::Native(Rc::new(RefCell::new(Native::PluginMethod(
            "getName".to_owned(),
        ))))),
        // Нативные методы BasePlugin возвращаются как Bound и
        // диспетчеризуются в call_plugin_base_method при вызове.
        "get_setting"
        | "set_setting"
        | "export_settings"
        | "import_settings"
        | "add_hook"
        | "add_on_send_message_hook"
        | "add_menu_item"
        | "remove_menu_item" => Ok(Value::Bound {
            obj: inst.clone(),
            name: attr.to_owned(),
        }),
        _ => Err(PyException::new(
            "AttributeError",
            format!(
                "у BasePlugin нет атрибута «{attr}» (доступны logger, getName, get_setting, set_setting, add_hook, add_on_send_message_hook, add_menu_item, remove_menu_item, export_settings, import_settings)"
            ),
        )),
    }
}

/// Вызов нативного значения: конструкторы SDK-классов, встроенные функции.
pub fn call_native(
    interp: &mut Interp,
    n: &Native,
    args: Vec<Value>,
    kwargs: Vec<(String, Value)>,
) -> Result<Value, PyException> {
    match n {
        Native::Builtin(name) => interp.call_builtin(name, args, kwargs),
        Native::EnumClass { class, .. } => {
            if class == "__constructor__" {
                return hook_result_constructor(args, kwargs);
            }
            if class.starts_with("__row_") {
                return row_constructor(class, args, kwargs);
            }
            if class == "__menu_item_data__" {
                return menu_item_data_constructor(args, kwargs);
            }
            Err(PyException::new(
                "TypeError",
                format!("класс {class} не вызывается напрямую"),
            ))
        }
        Native::JsonModule => Err(PyException::new(
            "TypeError",
            "функции json вызываются как json.dumps(...)/json.loads(...)",
        )),
        Native::Typing(_) => Ok(Value::None),
        Native::PluginMethod(name) => call_plugin_base_method(interp, name, args, kwargs),
        _ => Err(PyException::new("TypeError", "объект не вызываем")),
    }
}

/// Вызов метода нативного объекта.
pub fn call_native_method(
    interp: &mut Interp,
    n: &Native,
    method: &str,
    args: Vec<Value>,
    kwargs: Vec<(String, Value)>,
) -> Result<Value, PyException> {
    let _ = kwargs;
    match n {
        Native::Module { name, exports } => {
            if let Some(value) = exports.get(method) {
                return interp.call(value, args, Vec::new());
            }
            Err(PyException::new(
                "ImportError",
                format!("в модуле {name} нет имени {method}"),
            ))
        }
        Native::Logger => {
            let level = match method {
                "info" => "info",
                "debug" => "debug",
                "warning" | "warn" => "warning",
                "error" => "error",
                "exception" => "error",
                "dump" => "debug",
                _ => "info",
            };
            let parts: Vec<String> = args
                .iter()
                .map(|v| v.to_string_value())
                .collect::<Result<_, _>>()?;
            interp.sdk.borrow_mut().log(level, &parts.join(" "));
            Ok(Value::None)
        }
        Native::MessageCtx { .. } => {
            if method == "getId"
                && let Native::MessageCtx { message_id, .. } = n
            {
                return Ok(Value::Int(*message_id));
            }
            Err(PyException::new(
                "AttributeError",
                format!("у объекта сообщения нет метода {method}"),
            ))
        }
        Native::JsonModule => {
            if method == "dumps" {
                let v = args.first().cloned().unwrap_or(Value::None);
                let json = value_to_json(&v)?;
                return Ok(Value::str(serde_json::to_string(&json).unwrap_or_default()));
            }
            if method == "loads" {
                let text = args
                    .first()
                    .cloned()
                    .unwrap_or(Value::None)
                    .to_string_value()?;
                let json: serde_json::Value = serde_json::from_str(&text)
                    .map_err(|e| PyException::new("ValueError", format!("json.loads: {e}")))?;
                return json_to_value(&json);
            }
            Err(PyException::new(
                "AttributeError",
                format!("у модуля json нет функции {method}"),
            ))
        }
        _ => Err(PyException::new(
            "AttributeError",
            format!("нет метода {method}"),
        )),
    }
}

// ---------------------------------------------------------------------------
// Конструкторы SDK
// ---------------------------------------------------------------------------

fn kw_str(kwargs: &[(String, Value)], name: &str) -> Option<String> {
    kwargs
        .iter()
        .find(|(n, _)| n == name)
        .and_then(|(_, v)| v.to_string_value().ok())
}

fn kw_bool(kwargs: &[(String, Value)], name: &str) -> bool {
    kwargs
        .iter()
        .find(|(n, _)| n == name)
        .map(|(_, v)| v.truthy())
        .unwrap_or(false)
}

fn hook_result_constructor(
    args: Vec<Value>,
    kwargs: Vec<(String, Value)>,
) -> Result<Value, PyException> {
    let _ = args;
    let mut strategy = HookStrategyKind::Default;
    let mut params = None;
    for (name, value) in &kwargs {
        match name.as_str() {
            "strategy" => {
                if let Value::Native(n) = value
                    && let Native::EnumMember { class, name } = &*n.borrow()
                    && class == "HookStrategy"
                {
                    strategy = match name.as_str() {
                        "CANCEL" => HookStrategyKind::Cancel,
                        "MODIFY" => HookStrategyKind::Modify,
                        "MODIFY_FINAL" => HookStrategyKind::ModifyFinal,
                        _ => HookStrategyKind::Default,
                    };
                }
            }
            // Для pre_request_hook примеры SDK пишут request=...;
            // в Rustgram это тот же объект параметров sendMessage.
            "params" | "request" => params = Some(value.clone()),
            other => {
                return Err(PyException::unsupported_api(format!(
                    "HookResult({other}=...) относится к перехвату TL-апдейтов, который Rustgram не поддерживает (доступны strategy, params, request)"
                )));
            }
        }
    }
    Ok(Value::Native(Rc::new(RefCell::new(Native::HookResult {
        strategy: RefCell::new(strategy),
        params: RefCell::new(params),
    }))))
}

fn row_constructor(
    class: &str,
    args: Vec<Value>,
    kwargs: Vec<(String, Value)>,
) -> Result<Value, PyException> {
    let _ = args;
    let text = kw_str(&kwargs, "text")
        .or_else(|| kw_str(&kwargs, "hint"))
        .unwrap_or_default();
    let row = match class {
        "__row_header__" => RowData {
            kind: RowKind::Header,
            text,
            ..empty_row()
        },
        "__row_divider__" => RowData {
            kind: RowKind::Divider,
            text: kw_str(&kwargs, "text").unwrap_or_default(),
            ..empty_row()
        },
        "__row_switch__" => RowData {
            kind: RowKind::Switch,
            key: kw_str(&kwargs, "key"),
            text,
            default_bool: kw_bool(&kwargs, "default"),
            subtext: kw_str(&kwargs, "subtext"),
            icon: kw_str(&kwargs, "icon"),
            ..empty_row()
        },
        "__row_input__" => RowData {
            kind: RowKind::Input,
            key: kw_str(&kwargs, "key"),
            text,
            default_text: kw_str(&kwargs, "default").unwrap_or_default(),
            subtext: kw_str(&kwargs, "subtext"),
            icon: kw_str(&kwargs, "icon"),
            ..empty_row()
        },
        "__row_edittext__" => RowData {
            kind: RowKind::EditText,
            key: kw_str(&kwargs, "key"),
            text: kw_str(&kwargs, "hint").unwrap_or_default(),
            default_text: kw_str(&kwargs, "default").unwrap_or_default(),
            ..empty_row()
        },
        "__row_selector__" => RowData {
            kind: RowKind::Selector,
            key: kw_str(&kwargs, "key"),
            text,
            default_int: kwargs
                .iter()
                .find(|(n, _)| n == "default")
                .and_then(|(_, v)| match v {
                    Value::Int(i) => Some(*i),
                    Value::Bool(b) => Some(*b as i64),
                    _ => None,
                })
                .unwrap_or(0),
            items: kwargs
                .iter()
                .find(|(n, _)| n == "items")
                .and_then(|(_, v)| match v {
                    Value::List(l) => Some(
                        l.borrow()
                            .iter()
                            .map(|v| v.to_string_value().unwrap_or_default())
                            .collect(),
                    ),
                    _ => None,
                })
                .unwrap_or_default(),
            subtext: kw_str(&kwargs, "subtext"),
            icon: kw_str(&kwargs, "icon"),
            ..empty_row()
        },
        "__row_text__" => RowData {
            kind: RowKind::Text,
            text,
            subtext: kw_str(&kwargs, "subtext"),
            icon: kw_str(&kwargs, "icon"),
            is_red: kw_bool(&kwargs, "red"),
            is_accent: kw_bool(&kwargs, "accent"),
            ..empty_row()
        },
        "__row_custom__" => {
            return Err(PyException::unsupported_api(
                "строка настроек Custom требует Java-представления Android (view/factory) и не поддерживается на iOS; доступные строки: Header, Divider, Switch, Selector, Input, Text, EditText",
            ));
        }
        _ => {
            return Err(PyException::new(
                "TypeError",
                "неизвестный конструктор строки настроек",
            ));
        }
    };
    Ok(Value::Native(Rc::new(RefCell::new(Native::Row(row)))))
}

fn empty_row() -> RowData {
    RowData {
        kind: RowKind::Text,
        key: None,
        text: String::new(),
        subtext: None,
        icon: None,
        default_bool: false,
        default_int: 0,
        default_text: String::new(),
        items: Vec::new(),
        is_red: false,
        is_accent: false,
    }
}

// ---------------------------------------------------------------------------
// Нативные методы BasePlugin
// ---------------------------------------------------------------------------

pub fn call_plugin_base_method(
    interp: &mut Interp,
    method: &str,
    args: Vec<Value>,
    kwargs: Vec<(String, Value)>,
) -> Result<Value, PyException> {
    let sdk = interp.sdk.clone();
    match method {
        "get_setting" => {
            let key = args
                .first()
                .cloned()
                .unwrap_or(Value::None)
                .to_string_value()?;
            let default = args.get(1).cloned().unwrap_or(Value::None);
            Ok(sdk.borrow().settings.get(&key).cloned().unwrap_or(default))
        }
        "set_setting" => {
            let key = args
                .first()
                .cloned()
                .unwrap_or(Value::None)
                .to_string_value()?;
            let value = args.get(1).cloned().unwrap_or(Value::None);
            if !is_storable(&value) {
                return Err(PyException::new(
                    "TypeError",
                    "set_setting принимает только str/int/float/bool/None",
                ));
            }
            sdk.borrow_mut().settings.insert(key, value);
            sdk.borrow_mut().settings_dirty = true;
            let reload = args.get(2).map(|v| v.truthy()).unwrap_or(false)
                || kwargs
                    .iter()
                    .find(|(n, _)| n == "reload_settings")
                    .map(|(_, v)| v.truthy())
                    .unwrap_or(false);
            if reload {
                // В Rustgram настройки читаются напрямую из хранилища,
                // перезагрузка экрана не требуется.
            }
            Ok(Value::None)
        }
        "export_settings" => {
            let dict = Rc::new(RefCell::new(Vec::<(Value, Value)>::new()));
            for (k, v) in sdk.borrow().settings.iter() {
                super::py_interp::set_dict(&dict, &Value::str(k.clone()), v.clone())?;
            }
            Ok(Value::Dict(dict))
        }
        "import_settings" => {
            let source = args.first().cloned().unwrap_or(Value::None);
            if let Value::Dict(d) = &source {
                let pairs = d.borrow().clone();
                for (k, v) in pairs {
                    if is_storable(&v) {
                        let key = k.to_string_value()?;
                        sdk.borrow_mut().settings.insert(key, v);
                    }
                }
                sdk.borrow_mut().settings_dirty = true;
            }
            Ok(Value::None)
        }
        "add_hook" => {
            let name = args
                .first()
                .cloned()
                .unwrap_or(Value::None)
                .to_string_value()?;
            match name.as_str() {
                // Эти запросы мы можем честно перехватить: отправка сообщений
                // проходит через engine Rustgram.
                "TL_messages_sendMessage" => {
                    sdk.borrow_mut().pre_request_send = true;
                    Ok(Value::None)
                }
                other => {
                    let tl_like = other.starts_with("TL_");
                    if tl_like {
                        Err(PyException::unsupported_api(format!(
                            "перехват запроса `{other}` не поддерживается: Rustgram работает через TDLib JSON API и перехватывает только TL_messages_sendMessage"
                        )))
                    } else {
                        // Имена без TL_ — это внутренние запросы Android-клиента.
                        Err(PyException::unsupported_api(format!(
                            "перехват запроса `{other}` не поддерживается на iOS: доступен только TL_messages_sendMessage"
                        )))
                    }
                }
            }
        }
        "add_on_send_message_hook" => {
            sdk.borrow_mut().send_hook = true;
            Ok(Value::None)
        }
        "add_menu_item" => {
            let data = args.first().cloned().unwrap_or(Value::None);
            let Value::Native(n) = &data else {
                return Err(PyException::new(
                    "TypeError",
                    "add_menu_item ожидает MenuItemData(...)",
                ));
            };
            let Native::MenuItemData {
                menu,
                text,
                subtext,
                icon,
                on_click,
                item_id,
            } = &*n.borrow()
            else {
                return Err(PyException::new(
                    "TypeError",
                    "add_menu_item ожидает MenuItemData(...)",
                ));
            };
            let menu = match menu.as_str() {
                "MESSAGE_CONTEXT_MENU" => "message",
                "CHAT_ACTION_MENU" => "chat",
                "DRAWER_MENU" => {
                    return Err(PyException::unsupported_api(
                        "меню DRAWER_MENU (боковое меню Android) не существует в Rustgram; доступны MESSAGE_CONTEXT_MENU и CHAT_ACTION_MENU",
                    ));
                }
                "MAIN_MENU" => {
                    return Err(PyException::unsupported_api(
                        "меню MAIN_MENU (главное меню Android-клиента) не существует в Rustgram; доступен MESSAGE_CONTEXT_MENU и CHAT_ACTION_MENU",
                    ));
                }
                "PROFILE_ACTION_MENU" => {
                    return Err(PyException::unsupported_api(
                        "меню PROFILE_ACTION_MENU пока не подключено к экрану профиля Rustgram; доступен MESSAGE_CONTEXT_MENU и CHAT_ACTION_MENU",
                    ));
                }
                _ => {
                    return Err(PyException::new(
                        "TypeError",
                        "MenuItemData.menu_type должен быть значением MenuItemType",
                    ));
                }
            };
            let (plugin_id, existing) = {
                let ctx = sdk.borrow();
                (ctx.plugin_id.clone(), ctx.menu_items.len())
            };
            let item_id = item_id.clone().unwrap_or_else(|| format!("item{existing}"));
            let runtime = MenuItemRuntime {
                plugin_id,
                item_id: item_id.clone(),
                menu: menu.to_owned(),
                text: text.clone(),
                subtext: subtext.clone(),
                icon: icon.clone(),
                on_click: on_click.clone(),
            };
            sdk.borrow_mut().menu_items.push(runtime);
            Ok(Value::str(item_id))
        }
        "remove_menu_item" => {
            let item_id = args
                .first()
                .cloned()
                .unwrap_or(Value::None)
                .to_string_value()?;
            sdk.borrow_mut().menu_items.retain(|i| i.item_id != item_id);
            Ok(Value::None)
        }
        "getName" => Ok(Value::str(sdk.borrow().plugin_name.clone())),
        other => Err(PyException::new(
            "AttributeError",
            format!("метод BasePlugin.{other} не поддерживается интерпретатором плагинов Rustgram"),
        )),
    }
}

/// MenuItemData(...) — тоже конструктор через EnumClass-трюк? Нет: он
/// приходит из base_plugin и создаётся в `native_get_attr` → возвращаем
/// здесь настоящий конструктор. Чтобы не плодить варианты, MenuItemData
/// конструируется в `call_native` через специальный класс.
pub fn menu_item_data_constructor(
    args: Vec<Value>,
    kwargs: Vec<(String, Value)>,
) -> Result<Value, PyException> {
    let _ = args;
    let menu_type = kwargs
        .iter()
        .find(|(n, _)| n == "menu_type")
        .map(|(_, v)| v.clone());
    let menu = match &menu_type {
        Some(Value::Native(n)) => match &*n.borrow() {
            Native::EnumMember { class, name } if class == "MenuItemType" => name.clone(),
            _ => {
                return Err(PyException::new(
                    "TypeError",
                    "MenuItemData.menu_type должен быть значением MenuItemType",
                ));
            }
        },
        _ => {
            return Err(PyException::new(
                "TypeError",
                "MenuItemData требует menu_type",
            ));
        }
    };
    let text = kw_str(&kwargs, "text")
        .ok_or_else(|| PyException::new("TypeError", "MenuItemData требует text"))?;
    let on_click = kwargs
        .iter()
        .find(|(n, _)| n == "on_click")
        .map(|(_, v)| v.clone())
        .ok_or_else(|| PyException::new("TypeError", "MenuItemData требует on_click"))?;
    Ok(Value::Native(Rc::new(RefCell::new(Native::MenuItemData {
        menu,
        text,
        subtext: kw_str(&kwargs, "subtext"),
        icon: kw_str(&kwargs, "icon"),
        on_click,
        item_id: kw_str(&kwargs, "item_id"),
    }))))
}

fn is_storable(v: &Value) -> bool {
    matches!(
        v,
        Value::None | Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::Str(_)
    )
}

// ---------------------------------------------------------------------------
// Конвертация Value <-> JSON (модуль json и сохранение настроек)
// ---------------------------------------------------------------------------

pub fn value_to_json(v: &Value) -> Result<serde_json::Value, PyException> {
    Ok(match v {
        Value::None => serde_json::Value::Null,
        Value::Bool(b) => serde_json::Value::Bool(*b),
        Value::Int(i) => serde_json::json!(i),
        Value::Float(f) => serde_json::json!(f),
        Value::Str(s) => serde_json::Value::String(s.to_string()),
        Value::List(l) => {
            let mut out = Vec::with_capacity(l.borrow().len());
            for item in l.borrow().iter() {
                out.push(value_to_json(item)?);
            }
            serde_json::Value::Array(out)
        }
        Value::Tuple(t) => {
            let mut out = Vec::with_capacity(t.len());
            for item in t.iter() {
                out.push(value_to_json(item)?);
            }
            serde_json::Value::Array(out)
        }
        Value::Dict(d) => {
            let mut map = serde_json::Map::new();
            for (k, v) in d.borrow().iter() {
                let key = k.to_string_value()?;
                map.insert(key, value_to_json(v)?);
            }
            serde_json::Value::Object(map)
        }
        other => {
            return Err(PyException::new(
                "TypeError",
                format!("значение {} нельзя сериализовать в JSON", other.repr()),
            ));
        }
    })
}

pub fn json_to_value(json: &serde_json::Value) -> Result<Value, PyException> {
    Ok(match json {
        serde_json::Value::Null => Value::None,
        serde_json::Value::Bool(b) => Value::Bool(*b),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Value::Int(i)
            } else {
                Value::Float(n.as_f64().unwrap_or(0.0))
            }
        }
        serde_json::Value::String(s) => Value::str(s.clone()),
        serde_json::Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(json_to_value(item)?);
            }
            Value::List(Rc::new(RefCell::new(out)))
        }
        serde_json::Value::Object(map) => {
            let dict = Rc::new(RefCell::new(Vec::<(Value, Value)>::new()));
            for (k, v) in map {
                super::py_interp::set_dict(&dict, &Value::str(k.clone()), json_to_value(v)?)?;
            }
            Value::Dict(dict)
        }
    })
}

/// Ищет класс-наследник BasePlugin среди глобальных имён модуля.
/// Возвращает значение класса (экземпляр создаёт вызывающий код).
pub fn find_plugin_class(interp: &Interp) -> Option<Value> {
    let globals = interp.globals.borrow();
    let mut best: Option<(usize, &Value)> = None;
    for (name, value) in globals.iter() {
        if let Value::Class(class) = value
            && class.plugin_base
            && class.name != "BasePlugin"
        {
            let order = name.len();
            if best.map(|(o, _)| order < o).unwrap_or(true) {
                best = Some((order, value));
            }
        }
    }
    best.map(|(_, v)| v.clone())
}

/// Проверяет наличие метода у экземпляра.
pub fn instance_has_method(inst: &Rc<PyInstance>, name: &str) -> bool {
    find_method(&inst.class, name).is_some()
}
