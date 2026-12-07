//! Хост плагинов: установка, включение, хуки, настройки, меню.
//!
//! Все операции выполняются в одном выделенном потоке (см. `PluginManager`
//! в mod.rs), потому что интерпретатор однопоточный (`Rc`). Хост —
//! единственный владелец живых экземпляров плагинов.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::{Value as Json, json};

use super::py_interp::{Interp, PyException, Value};
use super::py_parse::{self, Module, PluginMeta};
use super::sdk::{self, HookStrategyKind, RowData, SdkCtx};

/// Максимальный размер .plugin файла.
const MAX_PLUGIN_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PluginStatus {
    Disabled,
    Loaded,
    Error,
}

pub struct PluginEntry {
    pub meta: PluginMeta,
    pub status: PluginStatus,
    /// Сообщение об ошибке загрузки (для статуса Error).
    pub error: Option<String>,
    /// Предупреждения совместимости (не мешают работе).
    pub warning: Option<String>,
    /// Пользователь включил плагин (сохраняется между перезапусками).
    pub enabled_intent: bool,
    /// Последние известные настройки (переживают выключение плагина).
    pub saved_settings: HashMap<String, Value>,
    /// Живой интерпретатор (None, если выключен или ошибка).
    live: Option<LivePlugin>,
}

struct LivePlugin {
    interp: Interp,
    instance: Rc<RefCell<Option<Value>>>,
    sdk: Rc<RefCell<SdkCtx>>,
}

impl LivePlugin {
    fn instance_value(&self) -> Option<Value> {
        self.instance.borrow().clone()
    }
}

/// Пункт меню без интерпретаторных значений — безопасно пересекает поток.
#[derive(Clone, Debug)]
pub struct MenuItemView {
    pub plugin_id: String,
    pub item_id: String,
    pub menu: String,
    pub text: String,
    pub subtext: Option<String>,
    pub icon: Option<String>,
}

pub struct PluginHost {
    dir: PathBuf,
    engine_enabled: bool,
    entries: Vec<PluginEntry>,
}

/// Результат обработки исходящего сообщения плагинами.
#[derive(Clone, Debug)]
pub struct OutgoingDecision {
    pub cancelled: bool,
    pub text: String,
    pub notice: Option<String>,
}

impl PluginHost {
    pub fn new(dir: impl AsRef<Path>) -> Self {
        let dir = dir.as_ref().to_path_buf();
        let mut host = Self {
            engine_enabled: false,
            entries: Vec::new(),
            dir,
        };
        host.load_index();
        host
    }

    fn sources_dir(&self) -> PathBuf {
        self.dir.join("sources")
    }

    fn index_path(&self) -> PathBuf {
        self.dir.join("index.json")
    }

    // -----------------------------------------------------------------
    // Персистентность
    // -----------------------------------------------------------------

    fn load_index(&mut self) {
        self.entries.clear();
        let _ = fs::create_dir_all(self.sources_dir());
        let Ok(raw) = fs::read_to_string(self.index_path()) else {
            return;
        };
        let Ok(json) = serde_json::from_str::<Json>(&raw) else {
            return;
        };
        self.engine_enabled = json
            .get("engine_enabled")
            .and_then(Json::as_bool)
            .unwrap_or(false);
        let Some(plugins) = json.get("plugins").and_then(Json::as_object) else {
            return;
        };
        for (id, record) in plugins {
            let source_path = self.sources_dir().join(format!("{id}.py"));
            let Ok(source) = fs::read_to_string(&source_path) else {
                continue;
            };
            let meta = match Self::parse_and_validate(&source) {
                Ok(meta) => meta,
                Err(e) => {
                    self.entries.push(PluginEntry {
                        meta: PluginMeta {
                            id: id.clone(),
                            name: id.clone(),
                            ..PluginMeta::default()
                        },
                        status: PluginStatus::Error,
                        error: Some(e),
                        warning: None,
                        enabled_intent: record
                            .get("enabled")
                            .and_then(Json::as_bool)
                            .unwrap_or(false),
                        saved_settings: Self::read_settings(record),
                        live: None,
                    });
                    continue;
                }
            };
            let enabled_intent = record
                .get("enabled")
                .and_then(Json::as_bool)
                .unwrap_or(false);
            let settings = Self::read_settings(record);
            let warning = Self::compat_warning(&meta);
            let mut entry = PluginEntry {
                meta,
                status: PluginStatus::Disabled,
                error: None,
                warning,
                enabled_intent,
                saved_settings: settings,
                live: None,
            };
            // Загружаем только если движок включён и пользователь
            // включал плагин (как exteraGram восстанавливает плагины).
            if enabled_intent && self.engine_enabled {
                self.load_plugin(&mut entry);
            }
            self.entries.push(entry);
        }
    }

    fn read_settings(record: &Json) -> HashMap<String, Value> {
        let mut out = HashMap::new();
        if let Some(map) = record.get("settings").and_then(Json::as_object) {
            for (k, v) in map {
                if let Ok(value) = sdk::json_to_value(v) {
                    out.insert(k.clone(), value);
                }
            }
        }
        out
    }

    fn save_index(&self) {
        let mut plugins = serde_json::Map::new();
        for entry in &self.entries {
            let enabled = entry.enabled_intent;
            let settings = match (&entry.live, entry.status == PluginStatus::Loaded) {
                (Some(live), true) => live.sdk.borrow().settings.clone(),
                _ => entry.saved_settings.clone(),
            };
            let mut map = serde_json::Map::new();
            map.insert("enabled".to_owned(), json!(enabled));
            let mut st = serde_json::Map::new();
            for (k, v) in settings {
                if let Ok(jv) = sdk::value_to_json(&v) {
                    st.insert(k, jv);
                }
            }
            map.insert("settings".to_owned(), Json::Object(st));
            plugins.insert(entry.meta.id.clone(), Json::Object(map));
        }
        let index = json!({
            "engine_enabled": self.engine_enabled,
            "plugins": plugins,
        });
        let _ = fs::create_dir_all(&self.dir);
        let _ = fs::write(
            self.index_path(),
            serde_json::to_string_pretty(&index).unwrap_or_default(),
        );
    }

    // -----------------------------------------------------------------
    // Установка
    // -----------------------------------------------------------------

    /// Разбирает и валидирует исходник плагина.
    fn parse_and_validate(source: &str) -> Result<PluginMeta, String> {
        let module = py_parse::parse_module(source)
            .map_err(|e| format!("ошибка синтаксиса плагина: {e}"))?;
        let meta =
            py_parse::extract_metadata(&module).map_err(|e| format!("ошибка метаданных: {e}"))?;
        if !py_parse::valid_plugin_id(&meta.id) {
            return Err(format!(
                "недопустимый __id__ «{}»: 2–32 символа, первый — буква, далее латиница/цифры/_/-",
                meta.id
            ));
        }
        if !meta.requirements.is_empty() {
            return Err(format!(
                "плагин требует PIP-пакеты ({}); установка PIP-зависимостей не поддерживается на iOS",
                meta.requirements.join(", ")
            ));
        }
        check_sdk_version(&meta.sdk_version)?;
        check_imports(&module)?;
        Ok(meta)
    }

    /// Устанавливает плагин из байтов .plugin/.py файла (или zip-архива).
    pub fn install(
        &mut self,
        filename: &str,
        data: &[u8],
    ) -> Result<(String, Option<String>), String> {
        if data.len() > MAX_PLUGIN_BYTES {
            return Err("файл плагина больше 2 МБ".to_owned());
        }
        let source = extract_source(filename, data)?;
        let meta = Self::parse_and_validate(&source)?;

        // Перезапись существующего плагина с тем же id допустима.
        if let Some(existing) = self.entries.iter().position(|e| e.meta.id == meta.id) {
            self.unload_entry(existing);
            self.entries.remove(existing);
        }

        let _ = fs::create_dir_all(self.sources_dir());
        let source_path = self.sources_dir().join(format!("{}.py", meta.id));
        fs::write(&source_path, &source)
            .map_err(|e| format!("не удалось сохранить плагин: {e}"))?;

        let warning = Self::compat_warning(&meta);
        let mut entry = PluginEntry {
            meta: meta.clone(),
            status: PluginStatus::Disabled,
            error: None,
            warning: warning.clone(),
            enabled_intent: false,
            saved_settings: HashMap::new(),
            live: None,
        };
        // Новые плагины выключены: пользователь включает их сам
        // (как это делает exteraGram). Но если движок включён, сразу
        // проверяем исполнимость, чтобы показать ошибку при установке.
        let mut install_error = None;
        if self.engine_enabled {
            let mut probe = PluginEntry {
                meta: meta.clone(),
                status: PluginStatus::Disabled,
                error: None,
                warning: None,
                enabled_intent: false,
                saved_settings: HashMap::new(),
                live: None,
            };
            self.load_plugin(&mut probe);
            if let Some(err) = probe.error {
                entry.status = PluginStatus::Error;
                entry.error = Some(err.clone());
                install_error = Some(err);
            }
        }
        self.entries.push(entry);
        self.save_index();
        match install_error {
            Some(err) => Err(err),
            None => Ok((meta.id.clone(), warning)),
        }
    }

    fn compat_warning(meta: &PluginMeta) -> Option<String> {
        if !meta.app_version.is_empty() {
            return Some(format!(
                "__app_version__ = «{}» относится к версии exteraGram для Android; в Rustgram этот параметр не проверяется",
                meta.app_version
            ));
        }
        None
    }

    // -----------------------------------------------------------------
    // Включение / выключение / удаление
    // -----------------------------------------------------------------

    /// Исполняет модуль плагина, создаёт экземпляр и вызывает
    /// on_plugin_load. Ошибки попадают в entry.error.
    fn load_plugin(&mut self, entry: &mut PluginEntry) {
        let source_path = self.sources_dir().join(format!("{}.py", entry.meta.id));
        let Ok(source) = fs::read_to_string(&source_path) else {
            entry.status = PluginStatus::Error;
            entry.error = Some("исходник плагина не найден".to_owned());
            return;
        };
        let settings = entry.saved_settings.clone();
        let sdk_ctx = Rc::new(RefCell::new(SdkCtx::new(
            &entry.meta.id,
            &entry.meta.name,
            settings,
        )));
        let mut interp = Interp::new(sdk_ctx.clone());
        interp.install_builtins();
        let module = match py_parse::parse_module(&source) {
            Ok(m) => m,
            Err(e) => {
                entry.status = PluginStatus::Error;
                entry.error = Some(format!("ошибка синтаксиса плагина: {e}"));
                return;
            }
        };
        if let Err(e) = interp.exec_module(&module) {
            entry.status = PluginStatus::Error;
            entry.error = Some(format!(
                "ошибка выполнения модуля: {}",
                exception_message(&e)
            ));
            sdk_ctx
                .borrow_mut()
                .log("error", &format!("load: {}", exception_message(&e)));
            return;
        }
        let Some(class_value) = sdk::find_plugin_class(&interp) else {
            entry.status = PluginStatus::Error;
            entry.error = Some("в плагине нет класса-наследника BasePlugin".to_owned());
            return;
        };
        let instance_slot: Rc<RefCell<Option<Value>>> = Rc::new(RefCell::new(None));
        let instance = match interp.call(&class_value, Vec::new(), Vec::new()) {
            Ok(v) => v,
            Err(e) => {
                entry.status = PluginStatus::Error;
                entry.error = Some(format!(
                    "ошибка создания плагина: {}",
                    exception_message(&e)
                ));
                return;
            }
        };
        *instance_slot.borrow_mut() = Some(instance);
        // on_plugin_load
        if let Some(Value::Instance(inst)) = instance_slot.borrow().clone()
            && sdk::instance_has_method(&inst, "on_plugin_load")
            && let Err(e) = interp.call(
                &Value::Bound {
                    obj: inst.clone(),
                    name: "on_plugin_load".to_owned(),
                },
                Vec::new(),
                Vec::new(),
            )
        {
            entry.status = PluginStatus::Error;
            entry.error = Some(format!("on_plugin_load: {}", exception_message(&e)));
            sdk_ctx.borrow_mut().log(
                "error",
                &format!("on_plugin_load: {}", exception_message(&e)),
            );
            return;
        }
        entry.status = PluginStatus::Loaded;
        entry.error = None;
        entry.live = Some(LivePlugin {
            interp,
            instance: instance_slot,
            sdk: sdk_ctx,
        });
    }

    fn unload_entry(&mut self, index: usize) {
        let entry = &mut self.entries[index];
        if let Some(mut live) = entry.live.take() {
            // Сохраняем последние настройки плагина.
            entry.saved_settings = live.sdk.borrow().settings.clone();
            if let Some(Value::Instance(inst)) = live.instance_value()
                && sdk::instance_has_method(&inst, "on_plugin_unload")
            {
                let _ = live.interp.call(
                    &Value::Bound {
                        obj: inst,
                        name: "on_plugin_unload".to_owned(),
                    },
                    Vec::new(),
                    Vec::new(),
                );
            }
        }
        if entry.status == PluginStatus::Loaded {
            entry.status = PluginStatus::Disabled;
        }
    }

    fn entry_index(&self, id: &str) -> Option<usize> {
        self.entries.iter().position(|e| e.meta.id == id)
    }

    pub fn enable(&mut self, id: &str) -> Result<(), String> {
        let index = self
            .entry_index(id)
            .ok_or_else(|| format!("плагин {id} не установлен"))?;
        if !self.engine_enabled {
            return Err("движок плагинов выключен; включите его в настройках".to_owned());
        }
        self.entries[index].enabled_intent = true;
        if self.entries[index].status == PluginStatus::Loaded {
            self.save_index();
            return Ok(());
        }
        // Перезагружаем плагин заново (чистое состояние, прежние настройки).
        let meta = self.entries[index].meta.clone();
        let warning = self.entries[index].warning.clone();
        let saved_settings = self.entries[index].saved_settings.clone();
        let enabled_intent = self.entries[index].enabled_intent;
        let mut fresh = PluginEntry {
            meta,
            status: PluginStatus::Disabled,
            error: None,
            warning,
            enabled_intent,
            saved_settings,
            live: None,
        };
        self.load_plugin(&mut fresh);
        let error = fresh.error.clone();
        let loaded = fresh.status == PluginStatus::Loaded;
        self.entries[index] = fresh;
        self.save_index();
        if loaded {
            Ok(())
        } else {
            Err(error.unwrap_or_else(|| "не удалось включить плагин".to_owned()))
        }
    }

    pub fn disable(&mut self, id: &str) -> Result<(), String> {
        let index = self
            .entry_index(id)
            .ok_or_else(|| format!("плагин {id} не установлен"))?;
        self.unload_entry(index);
        self.entries[index].enabled_intent = false;
        self.save_index();
        Ok(())
    }

    pub fn remove(&mut self, id: &str) -> Result<(), String> {
        let index = self
            .entry_index(id)
            .ok_or_else(|| format!("плагин {id} не установлен"))?;
        self.unload_entry(index);
        let _ = fs::remove_file(self.sources_dir().join(format!("{id}.py")));
        self.entries.remove(index);
        self.save_index();
        Ok(())
    }

    pub fn set_engine_enabled(&mut self, enabled: bool) {
        self.engine_enabled = enabled;
        if enabled {
            // Подгружаем плагины, которые пользователь включал ранее.
            let to_load: Vec<usize> = self
                .entries
                .iter()
                .enumerate()
                .filter(|(_, e)| e.enabled_intent && e.status != PluginStatus::Loaded)
                .map(|(i, _)| i)
                .collect();
            for i in to_load {
                let meta = self.entries[i].meta.clone();
                let warning = self.entries[i].warning.clone();
                let saved_settings = self.entries[i].saved_settings.clone();
                let enabled_intent = self.entries[i].enabled_intent;
                let mut fresh = PluginEntry {
                    meta,
                    status: PluginStatus::Disabled,
                    error: None,
                    warning,
                    enabled_intent,
                    saved_settings,
                    live: None,
                };
                self.load_plugin(&mut fresh);
                self.entries[i] = fresh;
            }
        } else {
            for i in 0..self.entries.len() {
                self.unload_entry(i);
            }
        }
        self.save_index();
    }

    // -----------------------------------------------------------------
    // Запросы состояния
    // -----------------------------------------------------------------

    pub fn is_engine_enabled(&self) -> bool {
        self.engine_enabled
    }

    pub fn entries(&self) -> Vec<PluginSnapshot> {
        self.entries
            .iter()
            .map(|e| PluginSnapshot {
                id: e.meta.id.clone(),
                name: e.meta.name.clone(),
                description: e.meta.description.clone(),
                author: e.meta.author.clone(),
                version: e.meta.version.clone(),
                icon: e.meta.icon.clone(),
                categories: e.meta.categories.clone(),
                status: e.status,
                error: e.error.clone(),
                warning: e.warning.clone(),
                has_settings: e
                    .live
                    .as_ref()
                    .map(|l| {
                        l.instance_value()
                            .map(|v| {
                                matches!(v, Value::Instance(inst)
                                    if sdk::instance_has_method(&inst, "create_settings"))
                            })
                            .unwrap_or(false)
                    })
                    .unwrap_or(false),
            })
            .collect()
    }

    pub fn menu_items(&self) -> Vec<MenuItemView> {
        let mut out = Vec::new();
        for entry in &self.entries {
            if entry.status != PluginStatus::Loaded {
                continue;
            }
            if let Some(live) = &entry.live {
                for item in &live.sdk.borrow().menu_items {
                    out.push(MenuItemView {
                        plugin_id: item.plugin_id.clone(),
                        item_id: item.item_id.clone(),
                        menu: item.menu.clone(),
                        text: item.text.clone(),
                        subtext: item.subtext.clone(),
                        icon: item.icon.clone(),
                    });
                }
            }
        }
        out
    }

    // -----------------------------------------------------------------
    // Настройки
    // -----------------------------------------------------------------

    pub fn settings_rows(&mut self, id: &str) -> Result<Vec<RowData>, String> {
        let index = self
            .entry_index(id)
            .ok_or_else(|| format!("плагин {id} не установлен"))?;
        if self.entries[index].status != PluginStatus::Loaded {
            return Err("плагин выключен или не загрузился".to_owned());
        }
        let live = self.entries[index]
            .live
            .as_mut()
            .ok_or("плагин не загружен")?;
        let Some(Value::Instance(inst)) = live.instance_value() else {
            return Err("плагин не загружен".to_owned());
        };
        if !sdk::instance_has_method(&inst, "create_settings") {
            return Ok(Vec::new());
        }
        let result = live.interp.call(
            &Value::Bound {
                obj: inst,
                name: "create_settings".to_owned(),
            },
            Vec::new(),
            Vec::new(),
        );
        let rows = match result {
            Ok(Value::List(items)) => items,
            Ok(_) => return Err("create_settings вернул не список".to_owned()),
            Err(e) => {
                let message = exception_message(&e);
                self.entries[index].status = PluginStatus::Error;
                self.entries[index].error = Some(format!("create_settings: {message}"));
                return Err(format!("create_settings: {message}"));
            }
        };
        let mut out = Vec::new();
        for row in rows.borrow().iter() {
            if let Value::Native(n) = row
                && let sdk::Native::Row(data) = &*n.borrow()
            {
                out.push(data.clone());
            }
        }
        Ok(out)
    }

    pub fn set_setting(&mut self, id: &str, key: &str, value: Value) -> Result<(), String> {
        let index = self
            .entry_index(id)
            .ok_or_else(|| format!("плагин {id} не установлен"))?;
        {
            let live = self.entries[index]
                .live
                .as_ref()
                .ok_or("плагин не загружен")?;
            live.sdk
                .borrow_mut()
                .settings
                .insert(key.to_owned(), value.clone());
            live.sdk.borrow_mut().settings_dirty = true;
        }
        self.entries[index]
            .saved_settings
            .insert(key.to_owned(), value);
        self.save_index();
        Ok(())
    }

    // -----------------------------------------------------------------
    // Хук исходящего сообщения
    // -----------------------------------------------------------------

    /// Пропускает текст сообщения через on_send_message_hook /
    /// pre_request_hook(TL_messages_sendMessage) всех включённых плагинов.
    pub fn process_outgoing(
        &mut self,
        chat_id: i64,
        topic_id: i32,
        text: &str,
    ) -> OutgoingDecision {
        let mut current = text.to_owned();
        let order: Vec<usize> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.status == PluginStatus::Loaded)
            .map(|(i, _)| i)
            .collect();
        for i in order {
            let (send_hook, pre_request) = {
                let entry = &self.entries[i];
                match &entry.live {
                    Some(live) => (
                        live.sdk.borrow().send_hook,
                        live.sdk.borrow().pre_request_send,
                    ),
                    None => (false, false),
                }
            };
            if !send_hook && !pre_request {
                continue;
            }
            let name = self.entries[i].meta.name.clone();
            let hook_failure = {
                let entry = &mut self.entries[i];
                let Some(live) = entry.live.as_mut() else {
                    continue;
                };
                let Some(Value::Instance(inst)) = live.instance_value() else {
                    continue;
                };
                // Один и тот же params-объект для всех хуков плагина.
                let params = Value::Native(Rc::new(RefCell::new(sdk::Native::Params {
                    message: RefCell::new(current.clone()),
                    chat_id,
                    topic_id,
                    reply_to_message_id: RefCell::new(0),
                })));
                let mut result: Option<HookStrategyKind> = None;
                let mut failure: Option<String> = None;
                if send_hook && sdk::instance_has_method(&inst, "on_send_message_hook") {
                    match live.interp.call(
                        &Value::Bound {
                            obj: inst.clone(),
                            name: "on_send_message_hook".to_owned(),
                        },
                        vec![Value::Int(0), params.clone()],
                        Vec::new(),
                    ) {
                        Ok(Value::Native(n)) => {
                            if let sdk::Native::HookResult {
                                strategy,
                                params: p,
                            } = &*n.borrow()
                            {
                                result = Some(strategy.borrow().clone());
                                if let Some(Value::Native(pn)) = p.borrow().clone()
                                    && let sdk::Native::Params { message, .. } = &*pn.borrow()
                                {
                                    current = message.borrow().clone();
                                }
                            }
                        }
                        Ok(_) => {}
                        Err(e) => failure = Some(exception_message(&e)),
                    }
                }
                if failure.is_none()
                    && pre_request
                    && result.is_none()
                    && sdk::instance_has_method(&inst, "pre_request_hook")
                {
                    match live.interp.call(
                        &Value::Bound {
                            obj: inst.clone(),
                            name: "pre_request_hook".to_owned(),
                        },
                        vec![
                            Value::str("TL_messages_sendMessage"),
                            Value::Int(0),
                            params.clone(),
                        ],
                        Vec::new(),
                    ) {
                        Ok(Value::Native(n)) => {
                            if let sdk::Native::HookResult {
                                strategy,
                                params: p,
                            } = &*n.borrow()
                            {
                                result = Some(strategy.borrow().clone());
                                if let Some(Value::Native(pn)) = p.borrow().clone()
                                    && let sdk::Native::Params { message, .. } = &*pn.borrow()
                                {
                                    current = message.borrow().clone();
                                }
                            }
                        }
                        Ok(_) => {}
                        Err(e) => failure = Some(exception_message(&e)),
                    }
                }
                (result, failure)
            };
            if let Some(message) = hook_failure.1 {
                let entry = &mut self.entries[i];
                entry.status = PluginStatus::Error;
                entry.error = Some(format!("on_send_message_hook: {message}"));
                if let Some(live) = entry.live.as_ref() {
                    live.sdk.borrow_mut().log("error", &message);
                }
                continue;
            }
            match hook_failure_result(&hook_failure.0) {
                HookOutcome::Cancel => {
                    return OutgoingDecision {
                        cancelled: true,
                        text: current,
                        notice: Some(format!("плагин «{name}» отменил отправку сообщения")),
                    };
                }
                HookOutcome::Modified => {
                    if current.trim().is_empty() {
                        return OutgoingDecision {
                            cancelled: true,
                            text: current,
                            notice: Some(format!("плагин «{name}» очистил текст сообщения")),
                        };
                    }
                }
                HookOutcome::ModifiedFinal => {
                    return OutgoingDecision {
                        cancelled: false,
                        text: current,
                        notice: None,
                    };
                }
                HookOutcome::Pass => {}
            }
        }
        OutgoingDecision {
            cancelled: false,
            text: current,
            notice: None,
        }
    }

    // -----------------------------------------------------------------
    // События приложения и меню
    // -----------------------------------------------------------------

    pub fn app_event(&mut self, event: &str) {
        let member = Value::Native(Rc::new(RefCell::new(sdk::Native::EnumMember {
            class: "AppEvent".to_owned(),
            name: event.to_owned(),
        })));
        let order: Vec<usize> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.status == PluginStatus::Loaded)
            .map(|(i, _)| i)
            .collect();
        for i in order {
            let failure = {
                let entry = &mut self.entries[i];
                let Some(live) = entry.live.as_mut() else {
                    continue;
                };
                let Some(Value::Instance(inst)) = live.instance_value() else {
                    continue;
                };
                if !sdk::instance_has_method(&inst, "on_app_event") {
                    continue;
                }
                live.interp
                    .call(
                        &Value::Bound {
                            obj: inst,
                            name: "on_app_event".to_owned(),
                        },
                        vec![member.clone()],
                        Vec::new(),
                    )
                    .err()
                    .map(|e| exception_message(&e))
            };
            if let Some(message) = failure {
                let entry = &mut self.entries[i];
                entry.status = PluginStatus::Error;
                entry.error = Some(format!("on_app_event: {message}"));
            }
        }
    }

    /// Вызывает обработчик пункта меню с контекстом сообщения.
    pub fn invoke_menu_item(
        &mut self,
        plugin_id: &str,
        item_id: &str,
        chat_id: i64,
        message: Option<(i64, String, String)>,
    ) -> Result<(), String> {
        let index = self
            .entry_index(plugin_id)
            .ok_or_else(|| format!("плагин {plugin_id} не установлен"))?;
        let item = {
            let entry = &self.entries[index];
            let live = entry.live.as_ref().ok_or("плагин не загружен")?;
            live.sdk
                .borrow()
                .menu_items
                .iter()
                .find(|i| i.item_id == item_id)
                .cloned()
                .ok_or_else(|| format!("пункт меню {item_id} не найден"))?
        };
        let message_value = message
            .map(|(message_id, text, sender)| {
                Value::Native(Rc::new(RefCell::new(sdk::Native::MessageCtx {
                    chat_id,
                    message_id,
                    text,
                    sender_name: sender,
                })))
            })
            .unwrap_or(Value::None);
        let dict = Rc::new(RefCell::new(Vec::<(Value, Value)>::new()));
        super::py_interp::set_dict(&dict, &Value::str("account"), Value::Int(0)).unwrap();
        super::py_interp::set_dict(&dict, &Value::str("chat_id"), Value::Int(chat_id)).unwrap();
        super::py_interp::set_dict(&dict, &Value::str("dialog_id"), Value::Int(chat_id)).unwrap();
        super::py_interp::set_dict(&dict, &Value::str("message"), message_value).unwrap();
        let context = Value::Dict(dict);
        let outcome = {
            let entry = &mut self.entries[index];
            let Some(live) = entry.live.as_mut() else {
                return Err("плагин не загружен".to_owned());
            };
            live.interp
                .call(&item.on_click, vec![context], Vec::new())
                .err()
                .map(|e| exception_message(&e))
        };
        match outcome {
            None => Ok(()),
            Some(message) => {
                let entry = &mut self.entries[index];
                entry.status = PluginStatus::Error;
                entry.error = Some(format!("menu item «{}»: {message}", item.text));
                Err(message)
            }
        }
    }

    pub fn plugin_logs(&self, id: &str, limit: usize) -> Vec<String> {
        let Some(index) = self.entry_index(id) else {
            return Vec::new();
        };
        let Some(live) = self.entries[index].live.as_ref() else {
            return Vec::new();
        };
        let logs = live.sdk.borrow().logs.clone();
        logs.into_iter()
            .rev()
            .take(limit)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect()
    }
}

enum HookOutcome {
    Pass,
    Cancel,
    Modified,
    ModifiedFinal,
}

fn hook_failure_result(result: &Option<HookStrategyKind>) -> HookOutcome {
    match result {
        Some(HookStrategyKind::Cancel) => HookOutcome::Cancel,
        Some(HookStrategyKind::Modify) => HookOutcome::Modified,
        Some(HookStrategyKind::ModifyFinal) => HookOutcome::ModifiedFinal,
        _ => HookOutcome::Pass,
    }
}

/// Сообщение исключения для UI: unsupported-ошибки показываем как есть.
fn exception_message(e: &PyException) -> String {
    if e.unsupported {
        e.message.clone()
    } else if e.message.is_empty() {
        e.class.to_string()
    } else {
        format!("{}: {}", e.class, e.message)
    }
}

#[derive(Clone, Debug)]
pub struct PluginSnapshot {
    pub id: String,
    pub name: String,
    pub description: String,
    pub author: String,
    pub version: String,
    pub icon: String,
    pub categories: Vec<String>,
    pub status: PluginStatus,
    pub error: Option<String>,
    pub warning: Option<String>,
    pub has_settings: bool,
}

// ---------------------------------------------------------------------------
// Вспомогательные проверки
// ---------------------------------------------------------------------------

/// Сравнивает __sdk_version__ с реализованной версией SDK.
fn check_sdk_version(required: &str) -> Result<(), String> {
    let Some(rest) = required.strip_prefix(">=") else {
        return Ok(());
    };
    let mine = parse_version(sdk::SDK_VERSION);
    let theirs = parse_version(rest.trim());
    if theirs > mine {
        return Err(format!(
            "плагин требует SDK {required}, а Rustgram реализует {}",
            sdk::SDK_VERSION
        ));
    }
    Ok(())
}

fn parse_version(v: &str) -> Vec<u64> {
    v.split('.')
        .map(|p| {
            p.trim()
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse::<u64>()
                .unwrap_or(0)
        })
        .collect()
}

/// Ранняя проверка импортов: модули, которые точно не работают на iOS,
/// отвергаются ещё до исполнения плагина.
fn check_imports(module: &Module) -> Result<(), String> {
    for stmt in &module.body {
        match stmt {
            py_parse::Stmt::Import(names) => {
                for (path, _) in names {
                    check_import_path(path)?;
                }
            }
            py_parse::Stmt::ImportFrom { module: path, .. } => check_import_path(path)?,
            _ => {}
        }
    }
    Ok(())
}

fn check_import_path(path: &str) -> Result<(), String> {
    match sdk::module_rejection_reason(path) {
        Some(why) => Err(format!(
            "плагин импортирует модуль `{path}`, который не поддерживается на iOS: {why}"
        )),
        None => Ok(()),
    }
}

/// Достаёт исходник из файла плагина: чистый Python или zip-архив.
fn extract_source(filename: &str, data: &[u8]) -> Result<String, String> {
    if data.starts_with(b"PK\x03\x04") {
        return extract_zip_source(filename, data);
    }
    String::from_utf8(data.to_vec())
        .map_err(|_| format!("файл {filename} не является UTF-8 текстом плагина"))
}

/// Минимальный разбор zip: без сжатия (stored) и deflate.
fn extract_zip_source(filename: &str, data: &[u8]) -> Result<String, String> {
    let cursor = std::io::Cursor::new(data.to_vec());
    let mut archive = zip::ZipArchive::new(cursor)
        .map_err(|e| format!("{filename}: не удалось прочитать zip-архив: {e}"))?;
    // refmap.yml → main: <path>; иначе main.py, plugin.py, первый *.py.
    let mut main_path: Option<String> = None;
    for i in 0..archive.len() {
        let Ok(mut entry) = archive.by_index(i) else {
            continue;
        };
        if entry.name().ends_with("refmap.yml")
            || entry.name().ends_with("refmap.yaml")
            || entry.name().ends_with("refmap.json")
        {
            let mut text = String::new();
            use std::io::Read;
            let _ = (&mut entry).take(64 * 1024).read_to_string(&mut text);
            for line in text.lines() {
                let line = line.trim();
                if let Some(rest) = line.strip_prefix("main:") {
                    main_path = Some(rest.trim().trim_matches('\'').trim_matches('"').to_owned());
                }
            }
        }
    }
    let candidates: Vec<String> = if let Some(path) = main_path {
        vec![path]
    } else {
        vec![
            "main.py".to_owned(),
            "plugin.py".to_owned(),
            "plugin/src/main.py".to_owned(),
        ]
    };
    // Пробуем известных кандидатов, потом первый *.py в архиве.
    for name in candidates {
        if let Ok(mut entry) = archive.by_name(&name) {
            let mut text = String::new();
            use std::io::Read;
            (&mut entry)
                .take(MAX_PLUGIN_BYTES as u64)
                .read_to_string(&mut text)
                .map_err(|_| format!("{filename}: не удалось прочитать {name}"))?;
            return Ok(text);
        }
    }
    for i in 0..archive.len() {
        let Ok(mut entry) = archive.by_index(i) else {
            continue;
        };
        if entry.name().ends_with(".py") {
            let mut text = String::new();
            use std::io::Read;
            (&mut entry)
                .take(MAX_PLUGIN_BYTES as u64)
                .read_to_string(&mut text)
                .map_err(|_| format!("{filename}: не удалось прочитать {}", entry.name()))?;
            return Ok(text);
        }
    }
    Err(format!("{filename}: в архиве нет .py файла плагина"))
}
