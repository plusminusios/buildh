//! Типы, которые пересекают границу FFI. Все они плоские и `Send + Sync`,
//! чтобы их можно было безопасно передавать в Swift из фонового потока.

/// Состояние плагина exteraGram.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum PluginStatus {
    /// Установлен, но выключен пользователем.
    Disabled,
    /// Загружен и исполняется.
    Loaded,
    /// Ошибка загрузки/выполнения (сообщение в `error_message`).
    Error,
}

/// Краткая информация о плагине для списка в настройках.
#[derive(Clone, Debug, uniffi::Record)]
pub struct PluginInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub author: String,
    pub version: String,
    pub icon: String,
    pub categories: Vec<String>,
    pub status: PluginStatus,
    pub error_message: Option<String>,
    /// Предупреждение совместимости (не мешает работе).
    pub warning: Option<String>,
    /// У плагина есть экран настроек (create_settings).
    pub has_settings: bool,
}

/// Результат установки .plugin файла.
#[derive(Clone, Debug, uniffi::Record)]
pub struct PluginInstallResult {
    pub ok: bool,
    pub plugin_id: Option<String>,
    /// Ошибка установки (формат/метаданные/неподдерживаемый API).
    pub error: Option<String>,
    /// Предупреждение совместимости.
    pub warning: Option<String>,
}

/// Тип строки настроек плагина (как ui.settings в SDK exteraGram).
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum PluginRowKind {
    Header,
    Divider,
    Switch,
    Input,
    EditText,
    Selector,
    Text,
}

/// Строка настроек плагина для отрисовки в SwiftUI.
#[derive(Clone, Debug, uniffi::Record)]
pub struct PluginSettingsRow {
    pub kind: PluginRowKind,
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

/// Решение хуков плагинов по исходящему сообщению.
#[derive(Clone, Debug, uniffi::Record)]
pub struct OutgoingMessageDecision {
    /// Плагин отменил отправку.
    pub cancelled: bool,
    /// Итоговый текст (может быть изменён плагином).
    pub text: String,
    /// Сообщение для пользователя (почему отменено).
    pub notice: Option<String>,
}

/// Пункт меню, добавленный плагином.
#[derive(Clone, Debug, uniffi::Record)]
pub struct PluginMenuItem {
    pub plugin_id: String,
    pub item_id: String,
    /// "message" — контекстное меню сообщения; "chat" — меню чата.
    pub menu: String,
    pub text: String,
    pub subtext: Option<String>,
    pub icon: Option<String>,
}

/// Параметры приложения Telegram (api_id/api_hash выдаются на my.telegram.org).
#[derive(Clone, Debug, uniffi::Record)]
pub struct ClientConfig {
    pub api_id: i32,
    pub api_hash: String,
    /// Путь к каталогу, где TDLib хранит локальную базу. Обязательно writable.
    pub database_directory: String,
    /// Каталог плагинов exteraGram (создаётся при необходимости).
    /// Пустая строка — поддержка плагинов отключена.
    pub plugins_directory: String,
    pub system_language_code: String,
    pub device_model: String,
    pub system_version: String,
    pub application_version: String,
}

/// Состояние авторизации. TDLib управляет им сам: приложение только отвечает
/// на запросы, которые приходят в `authorization_hint`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, uniffi::Enum)]
pub enum AuthState {
    #[default]
    WaitTdlibParameters,
    WaitEncryptionKey,
    WaitPhoneNumber,
    WaitEmailAddress,
    WaitEmailCode,
    WaitCode,
    WaitRegistration,
    WaitPassword,
    WaitPremiumPurchase,
    Ready,
    /// Пользователь выходит из аккаунта; TDLib ещё жив.
    LoggingOut,
    /// TDLib завершает работу. Это ещё не окончательное состояние.
    Closing,
    /// TDLib полностью закрыт; клиент нужно пересоздать.
    Closed,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ChatInfo {
    pub id: i64,
    pub title: String,
    pub last_message: Option<String>,
    pub unread_count: u32,
    /// Позиция в основном списке чатов; чем больше, тем выше чат.
    pub order: i64,
    pub is_channel: bool,
    /// Чат — форум: его сообщения разбиты на топики.
    pub is_forum: bool,
    /// Локальный путь к аватару, если файл уже скачан.
    pub photo_path: Option<String>,
    /// ID файла аватара чата (маленький); 0, если фото нет.
    pub photo_file_id: i32,
    /// Последнее прочитанное исходящее сообщение; нужно для галочек.
    pub last_read_outbox_message_id: i64,
    /// Чат закреплён в списке.
    pub is_pinned: bool,
    /// Чат находится в архиве.
    pub is_archived: bool,
    /// Для личного чата — id пользователя, иначе 0.
    pub user_id: i64,
    /// Присутствие собеседника в личном чате (токен userStatus*),
    /// пустая строка — данных нет.
    pub presence: String,
}

/// Реакция на сообщение.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ReactionInfo {
    pub emoji: String,
    pub count: u32,
    pub is_chosen: bool,
}

/// Подарок (актуальный/доступный).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct GiftInfo {
    pub id: i64,
    pub title: String,
    pub star_count: i64,
    pub is_premium: bool,
    pub is_for_birthday: bool,
    pub resale_count: u32,
    /// Уникальный/NFT-подарок (продажа/коллекционный).
    pub is_nft: bool,
}

/// Полученный подарок (в том числе NFT/уникальный).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ReceivedGiftInfo {
    pub received_gift_id: String,
    pub title: String,
    pub is_upgraded: bool,
    pub is_saved: bool,
    pub sender_name: String,
    pub date: i64,
}

/// Папка чатов.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct FolderInfo {
    pub id: i32,
    pub title: String,
}

/// Топик внутри форум-группы.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct TopicInfo {
    pub chat_id: i64,
    /// ID топика для `getForumTopicHistory`/`sendMessage`.
    pub id: i32,
    pub name: String,
    pub last_message: Option<String>,
    pub unread_count: u32,
    pub is_pinned: bool,
    pub is_closed: bool,
    pub is_general: bool,
    /// Порядок в списке топиков; чем больше, тем выше.
    pub order: i64,
}

/// Тип содержимого сообщения. Нужен UI, чтобы выбрать способ отображения.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, uniffi::Enum)]
pub enum MessageKind {
    #[default]
    Text,
    Photo,
    Video,
    Document,
    Audio,
    Voice,
    Sticker,
    Animation,
    Location,
    Contact,
    Poll,
    Call,
    Other,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct MessageInfo {
    /// Отрицательный id означает локальную (ещё не отправленную) запись.
    pub id: i64,
    pub chat_id: i64,
    /// Форум-топик сообщения; 0 — обычный чат.
    pub topic_id: i32,
    pub sender_name: String,
    /// Текст или подпись к медиа.
    pub text: String,
    pub kind: MessageKind,
    /// Локальный путь к фото/видео/документу, если TDLib уже скачал файл.
    pub media_path: Option<String>,
    pub file_name: Option<String>,
    /// Длительность медиа в секундах.
    pub duration: i64,
    pub width: i64,
    pub height: i64,
    /// ID файла TDLib; 0, если у сообщения нет загружаемого файла.
    pub media_file_id: i32,
    /// UNIX-время в секундах.
    pub date: i64,
    pub is_outgoing: bool,
    pub is_pending: bool,
    pub is_failed: bool,
    /// ID сообщения, на которое ответили; 0 если нет.
    pub reply_to_message_id: i64,
    /// Короткий текст/превью ответа.
    pub reply_preview: Option<String>,
    /// Сообщение было отредактировано.
    pub is_edited: bool,
    /// Реакции на сообщение.
    pub reactions: Vec<ReactionInfo>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct UserInfo {
    pub id: i64,
    pub first_name: String,
    pub last_name: String,
    pub username: String,
    pub phone_number: String,
    /// Локальный путь к аватару профиля, если файл уже скачан.
    pub photo_path: Option<String>,
    /// ID файла аватара (по возможности большого); 0, если фото нет.
    pub photo_file_id: i32,
    /// Описание профиля (bio).
    pub bio: String,
    /// Присутствие (токен userStatus*): online/offline/recently/lastWeek/lastMonth.
    pub status: String,
}

/// События, получаемые Swift-слоем. Реализуется на стороне Swift.
#[uniffi::export(foreign)]
pub trait ClientObserver: Send + Sync {
    fn on_authorization_state(&self, state: AuthState, hint: String);
    fn on_chats_changed(&self);
    fn on_messages_changed(&self, chat_id: i64);
    fn on_topics_changed(&self, chat_id: i64);
    fn on_error(&self, message: String);
}
