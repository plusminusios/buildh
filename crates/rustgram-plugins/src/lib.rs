//! Крейт `rustgram-plugins`: движок плагинов exteraGram для Rustgram.
//!
//! Публичный контракт:
//! - `PluginManager` — потокобезопасная ручка (host-мост), которой владеет
//!   `TelegramClient`; все вызовы уходят в выделенный поток хоста;
//! - `PluginHost` — однопоточное ядро (интерпретатор `Rc`), см. `host`;
//! - `sdk` — реализованное подмножество SDK 1.4.4.3; всё, что нельзя
//!   исполнить на iOS честно, отклоняется с понятной ошибкой;
//! - `py_parse`/`py_interp` — парсер (AST с метаданными `__id__`/`__name__/
//!   `__version__`/…) и интерпретатор Python-подмножества.

mod host;
pub mod py_interp;
pub mod py_parse;
mod sdk;

pub use host::{OutgoingDecision, PluginHost, PluginSnapshot, PluginStatus};
pub use sdk::{RowData, RowKind};

#[cfg(test)]
mod tests;

use std::sync::mpsc::{Sender, channel};
use std::thread;

use py_interp::Value;

/// Потокобезопасная обёртка над `PluginHost`. Клонабельна как ручка;
/// поток завершается, когда ручек не остаётся.
#[derive(Clone)]
pub struct PluginManager {
    tx: Option<Sender<Command>>,
}

enum Command {
    Call(Box<dyn FnOnce(&mut PluginHost) + Send>),
}

impl PluginManager {
    /// Создаёт менеджер с реальным потоком плагинов.
    pub fn new(plugins_dir: String) -> Self {
        if plugins_dir.is_empty() {
            return Self { tx: None };
        }
        let (tx, rx) = channel::<Command>();
        let dir = plugins_dir.clone();
        let spawned = thread::Builder::new()
            .name("rustgram-plugins".to_owned())
            .spawn(move || {
                let mut host = PluginHost::new(&dir);
                while let Ok(command) = rx.recv() {
                    match command {
                        Command::Call(f) => f(&mut host),
                    }
                }
            });
        match spawned {
            Ok(_) => Self { tx: Some(tx) },
            Err(_) => Self { tx: None },
        }
    }

    /// Пустой менеджер (каталог плагинов не задан): все операции — no-op.
    #[allow(dead_code)]
    pub fn disabled() -> Self {
        Self { tx: None }
    }

    fn call<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut PluginHost) -> R + Send + 'static,
    ) -> Option<R> {
        let tx = self.tx.as_ref()?;
        let (response_tx, response_rx) = channel::<R>();
        let closure = move |host: &mut PluginHost| {
            let _ = response_tx.send(f(host));
        };
        tx.send(Command::Call(Box::new(closure))).ok()?;
        response_rx.recv().ok()
    }

    // -----------------------------------------------------------------
    // Управление
    // -----------------------------------------------------------------

    pub fn is_engine_enabled(&self) -> bool {
        self.call(|h| h.is_engine_enabled()).unwrap_or(false)
    }

    pub fn set_engine_enabled(&self, enabled: bool) {
        let _ = self.call(move |h| h.set_engine_enabled(enabled));
    }

    pub fn snapshots(&self) -> Vec<PluginSnapshot> {
        self.call(|h| h.entries()).unwrap_or_default()
    }

    /// Устанавливает плагин из файла. Возвращает (id, предупреждение)
    /// или ошибку с понятным объяснением.
    pub fn install(
        &self,
        filename: String,
        data: Vec<u8>,
    ) -> Result<(String, Option<String>), String> {
        self.call(move |h| h.install(&filename, &data))
            .unwrap_or_else(|| Err("поток плагинов недоступен".to_owned()))
    }

    pub fn enable(&self, id: String) -> Result<(), String> {
        self.call(move |h| h.enable(&id))
            .unwrap_or_else(|| Err("поток плагинов недоступен".to_owned()))
    }

    pub fn disable(&self, id: String) -> Result<(), String> {
        self.call(move |h| h.disable(&id))
            .unwrap_or_else(|| Err("поток плагинов недоступен".to_owned()))
    }

    pub fn remove(&self, id: String) -> Result<(), String> {
        self.call(move |h| h.remove(&id))
            .unwrap_or_else(|| Err("поток плагинов недоступен".to_owned()))
    }

    // -----------------------------------------------------------------
    // Настройки
    // -----------------------------------------------------------------

    pub fn settings_rows(&self, id: String) -> Result<Vec<RowData>, String> {
        self.call(move |h| h.settings_rows(&id))
            .unwrap_or_else(|| Err("поток плагинов недоступен".to_owned()))
    }

    pub fn set_setting_bool(&self, id: String, key: String, value: bool) -> Result<(), String> {
        self.call(move |h| h.set_setting(&id, &key, Value::Bool(value)))
            .unwrap_or_else(|| Err("поток плагинов недоступен".to_owned()))
    }

    pub fn set_setting_int(&self, id: String, key: String, value: i64) -> Result<(), String> {
        self.call(move |h| h.set_setting(&id, &key, Value::Int(value)))
            .unwrap_or_else(|| Err("поток плагинов недоступен".to_owned()))
    }

    pub fn set_setting_text(&self, id: String, key: String, value: String) -> Result<(), String> {
        self.call(move |h| h.set_setting(&id, &key, Value::str(value)))
            .unwrap_or_else(|| Err("поток плагинов недоступен".to_owned()))
    }

    // -----------------------------------------------------------------
    // Хуки и события
    // -----------------------------------------------------------------

    /// Пропускает исходящее сообщение через хуки плагинов.
    pub fn process_outgoing(&self, chat_id: i64, topic_id: i32, text: String) -> OutgoingDecision {
        let fallback = text.clone();
        self.call(move |h| h.process_outgoing(chat_id, topic_id, &text))
            .unwrap_or(OutgoingDecision {
                cancelled: false,
                text: fallback,
                notice: None,
            })
    }

    /// Пункты меню, добавленные плагинами.
    pub fn menu_items(&self) -> Vec<host::MenuItemView> {
        self.call(|h| h.menu_items()).unwrap_or_default()
    }

    /// Вызвать обработчик пункта меню. `message` — (id, текст, отправитель).
    pub fn invoke_menu_item(
        &self,
        plugin_id: String,
        item_id: String,
        chat_id: i64,
        message: Option<(i64, String, String)>,
    ) -> Result<(), String> {
        self.call(move |h| h.invoke_menu_item(&plugin_id, &item_id, chat_id, message))
            .unwrap_or_else(|| Err("поток плагинов недоступен".to_owned()))
    }

    /// Событие жизненного цикла приложения: start/stop/pause/resume.
    pub fn app_event(&self, event: String) {
        let _ = self.call(move |h| h.app_event(&event));
    }

    /// Последние строки журнала плагина.
    pub fn plugin_logs(&self, id: String, limit: usize) -> Vec<String> {
        self.call(move |h| h.plugin_logs(&id, limit))
            .unwrap_or_default()
    }
}
