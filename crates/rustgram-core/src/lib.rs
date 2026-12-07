//! Ядро клиента Telegram для iOS.
//!
//! Swift видит только типы из `model` и объект `TelegramClient`; вся работа с
//! TDLib JSON API спрятана внутри `engine`. Движок плагинов exteraGram живёт
//! в отдельном крейте `rustgram-plugins` и подключён здесь как `plugin`.

mod capi;
mod engine;
mod json;
mod model;
mod settings;
mod transport;

// Крейт движка плагинов: интерпретатор, AST-метаданные, хуки, настройки,
// host-мост. Все прежние пути `crate::plugin::…` продолжают работать.
pub use rustgram_plugins as plugin;

// Настройки/темы/tg-ws-proxy — публичный UniFFI-слой.
pub use settings::{
    AppSettings, UiAppearanceSettings, UiDarkMode, UiLogLevel, UiNetworkSettings,
    UiPerformanceSettings, UiThemeDefinition, UiThemeId, UiWsProxyStatus, WsProxyBridge,
};

#[cfg(test)]
mod tests;

use std::sync::Arc;

use engine::ClientInner;
use model::{
    AuthState, ChatInfo, ClientConfig, ClientObserver, GiftInfo, MessageInfo,
    OutgoingMessageDecision, PluginInfo, PluginInstallResult, PluginMenuItem, PluginSettingsRow,
    ReceivedGiftInfo, TopicInfo, UserInfo,
};
use transport::JsonTransport;

uniffi::setup_scaffolding!();

pub use model::{
    AuthState as TelegramAuthState, ChatInfo as TelegramChat, ClientConfig as TelegramConfig,
    ClientObserver as TelegramClientObserver, MessageInfo as TelegramMessage,
    TopicInfo as TelegramTopic, UserInfo as TelegramUser,
};

/// Транспорт-заглушка для сборки без TDLib. В iOS-сборке используется
/// `TdlibTransport` (фича `tdlib-ffi`).
#[cfg(not(feature = "tdlib-ffi"))]
struct UnavailableTransport;

#[cfg(not(feature = "tdlib-ffi"))]
impl JsonTransport for UnavailableTransport {
    fn send(&self, _request: &str) {}
    fn receive(&self, _timeout_seconds: f64) -> Option<String> {
        None
    }
    fn close(&self) {}
}

/// Главный объект, который использует Swift.
#[derive(uniffi::Object)]
pub struct TelegramClient {
    inner: Arc<ClientInner>,
}

#[uniffi::export]
impl TelegramClient {
    /// Создаёт клиент и сразу запускает фоновой поток приёма обновлений.
    #[uniffi::constructor]
    pub fn new(config: ClientConfig, observer: Arc<dyn ClientObserver>) -> Arc<Self> {
        #[cfg(feature = "tdlib-ffi")]
        let transport: Arc<dyn JsonTransport> = Arc::new(transport::TdlibTransport::new());
        #[cfg(not(feature = "tdlib-ffi"))]
        let transport: Arc<dyn JsonTransport> = Arc::new(UnavailableTransport);

        Self::with_transport(config, observer, transport)
    }

    pub fn authorization_state(&self) -> AuthState {
        self.inner.authorization_state()
    }

    /// Подсказка для текущего шага авторизации (что именно ввести пользователю).
    pub fn authorization_hint(&self) -> String {
        self.inner.authorization_hint()
    }

    pub fn submit_phone(&self, phone: String) {
        self.inner.submit_phone(phone);
    }

    /// Повторно запросить состояние авторизации, не пересоздавая клиента.
    /// Нужно, если TDLib завис на подключении.
    pub fn retry_authorization(&self) {
        self.inner.retry_authorization();
    }

    pub fn submit_email(&self, email: String) {
        self.inner.submit_email(email);
    }

    pub fn submit_email_code(&self, code: String) {
        self.inner.submit_email_code(code);
    }

    pub fn submit_code(&self, code: String) {
        self.inner.submit_code(code);
    }

    pub fn submit_password(&self, password: String) {
        self.inner.submit_password(password);
    }

    pub fn register_user(&self, first_name: String, last_name: String) {
        self.inner.register_user(first_name, last_name);
    }

    /// Снимок списка чатов, уже отсортированный по активности.
    pub fn chats(&self) -> Vec<ChatInfo> {
        self.inner.chats()
    }

    /// Запросить ещё чаты (TDLib сам решает, сколько вернуть за раз).
    pub fn load_chats(&self) {
        self.inner.load_chats();
    }

    pub fn load_archived_chats(&self) {
        self.inner.load_archived_chats();
    }

    /// Список топиков форум-группы (сначала закреплённые).
    pub fn topics(&self, chat_id: i64) -> Vec<TopicInfo> {
        self.inner.topics(chat_id)
    }

    /// Загрузить следующую страницу топиков форум-группы.
    pub fn load_topics(&self, chat_id: i64) {
        self.inner.load_topics(chat_id);
    }

    pub fn has_more_topics(&self, chat_id: i64) -> bool {
        self.inner.has_more_topics(chat_id)
    }

    pub fn search_results(&self) -> Vec<MessageInfo> {
        self.inner.search_results()
    }

    pub fn search_chat_messages(&self, chat_id: i64, topic_id: i32, query: String) {
        self.inner.search_chat_messages(chat_id, topic_id, query);
    }

    pub fn pinned_message(&self, chat_id: i64) -> Option<MessageInfo> {
        self.inner.pinned_message(chat_id)
    }

    pub fn request_pinned_message(&self, chat_id: i64) {
        self.inner.request_pinned_message(chat_id);
    }

    pub fn contacts(&self) -> Vec<UserInfo> {
        self.inner.contacts()
    }

    pub fn load_contacts(&self) {
        self.inner.load_contacts();
    }

    pub fn create_private_chat(&self, user_id: i64) {
        self.inner.create_private_chat(user_id);
    }

    pub fn search_public_chat(&self, username: String) {
        self.inner.search_public_chat(username);
    }

    pub fn gifts(&self) -> Vec<GiftInfo> {
        self.inner.gifts()
    }

    pub fn load_available_gifts(&self) {
        self.inner.load_available_gifts();
    }

    pub fn send_gift(&self, gift_id: i64, user_id: i64) {
        self.inner.send_gift(gift_id, user_id);
    }

    pub fn received_gifts(&self) -> Vec<ReceivedGiftInfo> {
        self.inner.received_gifts()
    }

    pub fn load_received_gifts(&self) {
        self.inner.load_received_gifts();
    }

    /// Открыть чат или форум-топик: загрузить историю и отметить прочитанным.
    /// `topic_id = 0` означает обычный чат.
    pub fn open_chat(&self, chat_id: i64, topic_id: i32) {
        self.inner.open_chat(chat_id, topic_id);
    }

    /// Последние `limit` сообщений переписки в хронологическом порядке.
    pub fn messages(&self, chat_id: i64, topic_id: i32, limit: u32) -> Vec<MessageInfo> {
        self.inner.messages(chat_id, topic_id, limit as usize)
    }

    /// Загрузить предыдущую страницу истории.
    pub fn load_history(&self, chat_id: i64, topic_id: i32, from_message_id: i64) {
        self.inner.load_history(chat_id, topic_id, from_message_id);
    }

    /// Есть ли ещё история выше (для авто-подгрузки без кнопки).
    pub fn has_more_history(&self, chat_id: i64, topic_id: i32) -> bool {
        self.inner.has_more_history(chat_id, topic_id)
    }

    pub fn send_message(
        &self,
        chat_id: i64,
        topic_id: i32,
        text: String,
        reply_to_message_id: i64,
    ) {
        self.inner
            .send_message(chat_id, topic_id, text, reply_to_message_id);
    }

    /// Отправить фото из локального файла (путь доступен приложению).
    pub fn send_photo(
        &self,
        chat_id: i64,
        topic_id: i32,
        path: String,
        caption: String,
        reply_to_message_id: i64,
    ) {
        self.inner
            .send_photo(chat_id, topic_id, path, caption, reply_to_message_id);
    }

    /// Отправить видео из локального файла.
    pub fn send_video(
        &self,
        chat_id: i64,
        topic_id: i32,
        path: String,
        caption: String,
        reply_to_message_id: i64,
    ) {
        self.inner
            .send_video(chat_id, topic_id, path, caption, reply_to_message_id);
    }

    /// Отправить произвольный документ из локального файла.
    pub fn send_document(
        &self,
        chat_id: i64,
        topic_id: i32,
        path: String,
        caption: String,
        reply_to_message_id: i64,
    ) {
        self.inner
            .send_document(chat_id, topic_id, path, caption, reply_to_message_id);
    }

    pub fn edit_message_text(&self, chat_id: i64, message_id: i64, text: String) {
        self.inner.edit_message_text(chat_id, message_id, text);
    }

    pub fn delete_messages(&self, chat_id: i64, message_ids: Vec<i64>, revoke: bool) {
        self.inner.delete_messages(chat_id, message_ids, revoke);
    }

    pub fn forward_messages(
        &self,
        to_chat_id: i64,
        to_topic_id: i32,
        from_chat_id: i64,
        message_ids: Vec<i64>,
    ) {
        self.inner
            .forward_messages(to_chat_id, to_topic_id, from_chat_id, message_ids);
    }

    pub fn toggle_reaction(&self, chat_id: i64, message_id: i64, emoji: String) {
        self.inner.toggle_reaction(chat_id, message_id, emoji);
    }

    pub fn send_voice(&self, chat_id: i64, topic_id: i32, path: String, duration: i64) {
        self.inner.send_voice(chat_id, topic_id, path, duration);
    }

    pub fn delete_profile_photo(&self, file_id: i32) {
        self.inner.delete_profile_photo(file_id);
    }

    /// Выйти из аккаунта. TDLib сам переведёт состояние в WaitPhoneNumber.
    pub fn logout(&self) {
        self.inner.logout();
    }

    pub fn me(&self) -> Option<UserInfo> {
        self.inner.me()
    }

    /// Обновить свой профиль (имя, username, телефон, аватар).
    pub fn refresh_me(&self) {
        self.inner.refresh_me();
    }

    /// Изменить имя и фамилию в профиле.
    pub fn set_name(&self, first_name: String, last_name: String) {
        self.inner.set_name(first_name, last_name);
    }

    /// Изменить био (about).
    pub fn set_bio(&self, bio: String) {
        self.inner.set_bio(bio);
    }

    /// Изменить username (пустая строка — убрать).
    pub fn set_username(&self, username: String) {
        self.inner.set_username(username);
    }

    /// Установить фото профиля из локального файла.
    pub fn set_profile_photo(&self, path: String) {
        self.inner.set_profile_photo(path);
    }

    /// Корректно закрыть TDLib-клиента (дождаться сохранения базы).
    pub fn close(&self) {
        self.inner.close();
    }

    // MARK: - Плагины exteraGram

    /// Включён ли движок плагинов.
    pub fn plugins_engine_enabled(&self) -> bool {
        self.inner.plugins.is_engine_enabled()
    }

    /// Включить/выключить движок плагинов (выгружает все плагины).
    pub fn set_plugins_engine_enabled(&self, enabled: bool) {
        self.inner.plugins.set_engine_enabled(enabled);
    }

    /// Список установленных плагинов.
    pub fn plugins_list(&self) -> Vec<PluginInfo> {
        self.inner
            .plugins
            .snapshots()
            .into_iter()
            .map(|s| PluginInfo {
                id: s.id,
                name: s.name,
                description: s.description,
                author: s.author,
                version: s.version,
                icon: s.icon,
                categories: s.categories,
                status: match s.status {
                    plugin::PluginStatus::Disabled => model::PluginStatus::Disabled,
                    plugin::PluginStatus::Loaded => model::PluginStatus::Loaded,
                    plugin::PluginStatus::Error => model::PluginStatus::Error,
                },
                error_message: s.error,
                warning: s.warning,
                has_settings: s.has_settings,
            })
            .collect()
    }

    /// Установить плагин из содержимого .plugin/.py/zip файла.
    pub fn install_plugin(&self, filename: String, data: Vec<u8>) -> PluginInstallResult {
        match self.inner.plugins.install(filename, data) {
            Ok((id, warning)) => PluginInstallResult {
                ok: true,
                plugin_id: Some(id),
                error: None,
                warning,
            },
            Err(error) => PluginInstallResult {
                ok: false,
                plugin_id: None,
                error: Some(error),
                warning: None,
            },
        }
    }

    pub fn enable_plugin(&self, id: String) {
        if let Err(e) = self.inner.plugins.enable(id) {
            self.inner.observer.on_error(e);
        }
    }

    pub fn disable_plugin(&self, id: String) {
        if let Err(e) = self.inner.plugins.disable(id) {
            self.inner.observer.on_error(e);
        }
    }

    pub fn remove_plugin(&self, id: String) {
        if let Err(e) = self.inner.plugins.remove(id) {
            self.inner.observer.on_error(e);
        }
    }

    /// Строки настроек плагина (create_settings).
    pub fn plugin_settings(&self, id: String) -> Vec<PluginSettingsRow> {
        self.inner
            .plugins
            .settings_rows(id)
            .unwrap_or_default()
            .into_iter()
            .map(|r| PluginSettingsRow {
                kind: match r.kind {
                    plugin::RowKind::Header => model::PluginRowKind::Header,
                    plugin::RowKind::Divider => model::PluginRowKind::Divider,
                    plugin::RowKind::Switch => model::PluginRowKind::Switch,
                    plugin::RowKind::Input => model::PluginRowKind::Input,
                    plugin::RowKind::EditText => model::PluginRowKind::EditText,
                    plugin::RowKind::Selector => model::PluginRowKind::Selector,
                    plugin::RowKind::Text => model::PluginRowKind::Text,
                },
                key: r.key,
                text: r.text,
                subtext: r.subtext,
                icon: r.icon,
                default_bool: r.default_bool,
                default_int: r.default_int,
                default_text: r.default_text,
                items: r.items,
                is_red: r.is_red,
                is_accent: r.is_accent,
            })
            .collect()
    }

    pub fn set_plugin_setting_bool(&self, id: String, key: String, value: bool) {
        if let Err(e) = self.inner.plugins.set_setting_bool(id, key, value) {
            self.inner.observer.on_error(e);
        }
    }

    pub fn set_plugin_setting_int(&self, id: String, key: String, value: i64) {
        if let Err(e) = self.inner.plugins.set_setting_int(id, key, value) {
            self.inner.observer.on_error(e);
        }
    }

    pub fn set_plugin_setting_text(&self, id: String, key: String, value: String) {
        if let Err(e) = self.inner.plugins.set_setting_text(id, key, value) {
            self.inner.observer.on_error(e);
        }
    }

    /// Пропустить исходящее сообщение через хуки плагинов до отправки.
    /// Swift вызывает это до `send_message`, чтобы локальная копия
    /// показывала уже изменённый текст.
    pub fn process_outgoing_message(
        &self,
        chat_id: i64,
        topic_id: i32,
        text: String,
    ) -> OutgoingMessageDecision {
        let decision = self.inner.plugins.process_outgoing(chat_id, topic_id, text);
        OutgoingMessageDecision {
            cancelled: decision.cancelled,
            text: decision.text,
            notice: decision.notice,
        }
    }

    /// Пункты меню, которые плагины добавили в интерфейс.
    pub fn plugin_menu_items(&self) -> Vec<PluginMenuItem> {
        self.inner
            .plugins
            .menu_items()
            .into_iter()
            .map(|i| PluginMenuItem {
                plugin_id: i.plugin_id,
                item_id: i.item_id,
                menu: i.menu,
                text: i.text,
                subtext: i.subtext,
                icon: i.icon,
            })
            .collect()
    }

    /// Вызвать обработчик пункта меню плагина. `message` — (id, текст,
    /// отправитель) для контекстного меню сообщения.
    pub fn invoke_plugin_menu_item(
        &self,
        plugin_id: String,
        item_id: String,
        chat_id: i64,
        message_id: i64,
        message_text: String,
        sender_name: String,
    ) {
        let message = if message_id > 0 {
            Some((message_id, message_text, sender_name))
        } else {
            None
        };
        if let Err(e) = self
            .inner
            .plugins
            .invoke_menu_item(plugin_id, item_id, chat_id, message)
        {
            self.inner.observer.on_error(e);
        }
    }

    /// Событие приложения для плагинов: start/stop/pause/resume.
    pub fn notify_plugin_app_event(&self, event: String) {
        self.inner.plugins.app_event(event);
    }

    /// Последние строки журнала плагина (для экрана отладки).
    pub fn plugin_logs(&self, id: String) -> Vec<String> {
        self.inner.plugins.plugin_logs(id, 50)
    }
}

/// Нормализует номер телефона к международному виду `+<цифры>`.
///
/// Понимает `8` для России, префикс `00`, пробелы, дефисы и скобки.
/// Возвращает `None`, если номер некорректный.
#[uniffi::export]
pub fn normalize_phone(phone: String) -> Option<String> {
    json::normalize_phone(&phone)
}

impl TelegramClient {
    pub(crate) fn with_transport(
        config: ClientConfig,
        observer: Arc<dyn ClientObserver>,
        transport: Arc<dyn JsonTransport>,
    ) -> Arc<Self> {
        Arc::new(Self {
            inner: ClientInner::new(config, observer, transport),
        })
    }
}

impl Drop for TelegramClient {
    fn drop(&mut self) {
        self.inner.close();
    }
}
