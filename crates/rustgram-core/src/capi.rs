//! Плоский C API для не-Swift клиентов (например, будущих интеграций).
//!
//! Swift-клиент использует UniFFI; здесь есть отдельная C-обёртка: строки
//! передаются как UTF-8 JSON, а события — через callback.

use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::Arc;

use serde_json::{Value, json};

use crate::engine::ClientInner;
use crate::model::{
    AuthState, ChatInfo, ClientConfig, ClientObserver, MessageInfo, MessageKind, UserInfo,
};
use crate::transport::JsonTransport;

/// Тип события, которое Rust отправляет в C-клиент.
pub const RG_EVENT_AUTHORIZATION: i32 = 0;
pub const RG_EVENT_CHATS: i32 = 1;
pub const RG_EVENT_MESSAGES: i32 = 2;
pub const RG_EVENT_ERROR: i32 = 3;
pub const RG_EVENT_TOPICS: i32 = 4;

/// `context` — непрозрачный указатель, который вернёт Rust в callback.
/// `payload` — нуль-терминированная UTF-8 JSON-строка, валидная только
/// на время вызова callback.
pub type RgEventCallback =
    unsafe extern "C" fn(context: *mut c_void, event: i32, payload: *const c_char);

struct CallbackObserver {
    context: *mut c_void,
    callback: Option<RgEventCallback>,
}

// SAFETY: context — указатель на объект, который живёт не меньше клиента.
// Ответственность за это лежит на вызывающей стороне (Objective-C).
unsafe impl Send for CallbackObserver {}
unsafe impl Sync for CallbackObserver {}

impl CallbackObserver {
    fn emit(&self, event: i32, payload: &str) {
        let Some(callback) = self.callback else {
            return;
        };
        let Ok(payload) = CString::new(payload) else {
            return;
        };
        // SAFETY: callback и context переданы вызывающей стороной; строка
        // живёт до конца вызова.
        unsafe { callback(self.context, event, payload.as_ptr()) };
    }
}

impl ClientObserver for CallbackObserver {
    fn on_authorization_state(&self, state: AuthState, hint: String) {
        self.emit(
            RG_EVENT_AUTHORIZATION,
            &json!({"state": auth_state_name(state), "hint": hint}).to_string(),
        );
    }

    fn on_chats_changed(&self) {
        self.emit(RG_EVENT_CHATS, "{}");
    }

    fn on_messages_changed(&self, chat_id: i64) {
        self.emit(RG_EVENT_MESSAGES, &json!({"chat_id": chat_id}).to_string());
    }

    fn on_topics_changed(&self, chat_id: i64) {
        self.emit(RG_EVENT_TOPICS, &json!({"chat_id": chat_id}).to_string());
    }

    fn on_error(&self, message: String) {
        self.emit(RG_EVENT_ERROR, &json!({"message": message}).to_string());
    }
}

/// Непрозрачный клиент для Objective-C.
pub struct RgClient {
    inner: Arc<ClientInner>,
}

fn read_string(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    // SAFETY: вызывающая сторона обязана передать валидную C-строку.
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

fn into_c_string(value: String) -> *mut c_char {
    CString::new(value)
        .map(CString::into_raw)
        .unwrap_or(std::ptr::null_mut())
}

fn auth_state_name(state: AuthState) -> &'static str {
    match state {
        AuthState::WaitTdlibParameters => "waitTdlibParameters",
        AuthState::WaitEncryptionKey => "waitEncryptionKey",
        AuthState::WaitPhoneNumber => "waitPhoneNumber",
        AuthState::WaitEmailAddress => "waitEmailAddress",
        AuthState::WaitEmailCode => "waitEmailCode",
        AuthState::WaitCode => "waitCode",
        AuthState::WaitRegistration => "waitRegistration",
        AuthState::WaitPassword => "waitPassword",
        AuthState::WaitPremiumPurchase => "waitPremiumPurchase",
        AuthState::Ready => "ready",
        AuthState::LoggingOut => "loggingOut",
        AuthState::Closing => "closing",
        AuthState::Closed => "closed",
        AuthState::Other => "other",
    }
}

fn message_kind_name(kind: MessageKind) -> &'static str {
    match kind {
        MessageKind::Text => "text",
        MessageKind::Photo => "photo",
        MessageKind::Video => "video",
        MessageKind::Document => "document",
        MessageKind::Audio => "audio",
        MessageKind::Voice => "voice",
        MessageKind::Sticker => "sticker",
        MessageKind::Animation => "animation",
        MessageKind::Location => "location",
        MessageKind::Contact => "contact",
        MessageKind::Poll => "poll",
        MessageKind::Call => "call",
        MessageKind::Other => "other",
    }
}

fn chat_json(chat: &ChatInfo) -> Value {
    json!({
        "id": chat.id,
        "title": chat.title,
        "last_message": chat.last_message,
        "unread_count": chat.unread_count,
        "order": chat.order,
        "is_channel": chat.is_channel,
        "is_forum": chat.is_forum,
        "photo_path": chat.photo_path,
        "photo_file_id": chat.photo_file_id,
        "last_read_outbox_message_id": chat.last_read_outbox_message_id,
    })
}

fn message_json(message: &MessageInfo) -> Value {
    json!({
        "id": message.id,
        "chat_id": message.chat_id,
        "topic_id": message.topic_id,
        "sender_name": message.sender_name,
        "text": message.text,
        "kind": message_kind_name(message.kind),
        "media_path": message.media_path,
        "file_name": message.file_name,
        "duration": message.duration,
        "width": message.width,
        "height": message.height,
        "media_file_id": message.media_file_id,
        "date": message.date,
        "is_outgoing": message.is_outgoing,
        "is_pending": message.is_pending,
        "is_failed": message.is_failed,
        "reply_to_message_id": message.reply_to_message_id,
        "reply_preview": message.reply_preview,
        "is_edited": message.is_edited,
    })
}

fn user_json(user: &UserInfo) -> Value {
    json!({
        "id": user.id,
        "first_name": user.first_name,
        "last_name": user.last_name,
        "username": user.username,
        "phone_number": user.phone_number,
        "photo_path": user.photo_path,
        "photo_file_id": user.photo_file_id,
    })
}

fn make_transport() -> Arc<dyn JsonTransport> {
    #[cfg(feature = "tdlib-ffi")]
    {
        Arc::new(crate::transport::TdlibTransport::new())
    }
    #[cfg(not(feature = "tdlib-ffi"))]
    {
        struct NullTransport;
        impl JsonTransport for NullTransport {
            fn send(&self, _request: &str) {}
            fn receive(&self, _timeout_seconds: f64) -> Option<String> {
                None
            }
            fn close(&self) {}
        }
        Arc::new(NullTransport)
    }
}

/// Создаёт клиент. Возвращённый указатель нужно освободить `rg_client_free`.
///
/// # Safety
/// Все строковые аргументы должны быть валидными C-строками или NULL.
/// `context` должен жить, пока жив клиент.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_client_new(
    api_id: i32,
    api_hash: *const c_char,
    database_directory: *const c_char,
    system_language_code: *const c_char,
    device_model: *const c_char,
    system_version: *const c_char,
    application_version: *const c_char,
    context: *mut c_void,
    callback: Option<RgEventCallback>,
) -> *mut RgClient {
    let config = ClientConfig {
        api_id,
        api_hash: read_string(api_hash),
        database_directory: read_string(database_directory),
        plugins_directory: String::new(),
        system_language_code: read_string(system_language_code),
        device_model: read_string(device_model),
        system_version: read_string(system_version),
        application_version: read_string(application_version),
    };
    let observer = Arc::new(CallbackObserver { context, callback });
    let inner = ClientInner::new(config, observer, make_transport());
    Box::into_raw(Box::new(RgClient { inner }))
}

/// # Safety
/// `client` должен быть указателем, полученным из `rg_client_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_client_free(client: *mut RgClient) {
    if client.is_null() {
        return;
    }
    // SAFETY: указатель получен из Box::into_raw в rg_client_new.
    let client = unsafe { Box::from_raw(client) };
    client.inner.close();
}

/// # Safety
/// `client` должен быть валидным указателем.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_client_close(client: *mut RgClient) {
    if let Some(client) = unsafe { client.as_ref() } {
        client.inner.close();
    }
}

/// # Safety
/// `client` должен быть валидным указателем.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_client_submit_phone(client: *mut RgClient, phone: *const c_char) {
    if let Some(client) = unsafe { client.as_ref() } {
        client.inner.submit_phone(read_string(phone));
    }
}

/// # Safety
/// `client` должен быть валидным указателем.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_client_submit_code(client: *mut RgClient, code: *const c_char) {
    if let Some(client) = unsafe { client.as_ref() } {
        client.inner.submit_code(read_string(code));
    }
}

/// # Safety
/// `client` должен быть валидным указателем.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_client_submit_password(client: *mut RgClient, password: *const c_char) {
    if let Some(client) = unsafe { client.as_ref() } {
        client.inner.submit_password(read_string(password));
    }
}

/// # Safety
/// `client` должен быть валидным указателем.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_client_submit_email(client: *mut RgClient, email: *const c_char) {
    if let Some(client) = unsafe { client.as_ref() } {
        client.inner.submit_email(read_string(email));
    }
}

/// # Safety
/// `client` должен быть валидным указателем.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_client_submit_email_code(client: *mut RgClient, code: *const c_char) {
    if let Some(client) = unsafe { client.as_ref() } {
        client.inner.submit_email_code(read_string(code));
    }
}

/// # Safety
/// `client` должен быть валидным указателем.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_client_register_user(
    client: *mut RgClient,
    first_name: *const c_char,
    last_name: *const c_char,
) {
    if let Some(client) = unsafe { client.as_ref() } {
        client
            .inner
            .register_user(read_string(first_name), read_string(last_name));
    }
}

/// # Safety
/// `client` должен быть валидным указателем.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_client_retry_authorization(client: *mut RgClient) {
    if let Some(client) = unsafe { client.as_ref() } {
        client.inner.retry_authorization();
    }
}

/// # Safety
/// `client` должен быть валидным указателем.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_client_logout(client: *mut RgClient) {
    if let Some(client) = unsafe { client.as_ref() } {
        client.inner.logout();
    }
}

/// # Safety
/// `client` должен быть валидным указателем.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_client_load_chats(client: *mut RgClient) {
    if let Some(client) = unsafe { client.as_ref() } {
        client.inner.load_chats();
    }
}

/// # Safety
/// `client` должен быть валидным указателем.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_client_open_chat(client: *mut RgClient, chat_id: i64) {
    if let Some(client) = unsafe { client.as_ref() } {
        client.inner.open_chat(chat_id, 0);
    }
}

/// # Safety
/// `client` должен быть валидным указателем.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_client_load_history(
    client: *mut RgClient,
    chat_id: i64,
    from_message_id: i64,
) {
    if let Some(client) = unsafe { client.as_ref() } {
        client.inner.load_history(chat_id, 0, from_message_id);
    }
}

/// # Safety
/// `client` должен быть валидным указателем.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_client_send_message(
    client: *mut RgClient,
    chat_id: i64,
    text: *const c_char,
) {
    if let Some(client) = unsafe { client.as_ref() } {
        client.inner.send_message(chat_id, 0, read_string(text), 0);
    }
}

/// Возвращает JSON текущего состояния авторизации.
///
/// # Safety
/// `client` должен быть валидным указателем. Результат нужно освободить
/// через `rg_string_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_client_authorization_json(client: *mut RgClient) -> *mut c_char {
    let Some(client) = (unsafe { client.as_ref() }) else {
        return std::ptr::null_mut();
    };
    into_c_string(
        json!({
            "state": auth_state_name(client.inner.authorization_state()),
            "hint": client.inner.authorization_hint(),
        })
        .to_string(),
    )
}

/// # Safety
/// `client` должен быть валидным указателем. Результат нужно освободить
/// через `rg_string_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_client_chats_json(client: *mut RgClient) -> *mut c_char {
    let Some(client) = (unsafe { client.as_ref() }) else {
        return std::ptr::null_mut();
    };
    let chats: Vec<Value> = client.inner.chats().iter().map(chat_json).collect();
    into_c_string(Value::Array(chats).to_string())
}

/// # Safety
/// `client` должен быть валидным указателем. Результат нужно освободить
/// через `rg_string_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_client_messages_json(
    client: *mut RgClient,
    chat_id: i64,
    limit: u32,
) -> *mut c_char {
    let Some(client) = (unsafe { client.as_ref() }) else {
        return std::ptr::null_mut();
    };
    let messages: Vec<Value> = client
        .inner
        .messages(chat_id, 0, limit as usize)
        .iter()
        .map(message_json)
        .collect();
    into_c_string(Value::Array(messages).to_string())
}

/// # Safety
/// `client` должен быть валидным указателем. Результат нужно освободить
/// через `rg_string_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_client_me_json(client: *mut RgClient) -> *mut c_char {
    let Some(client) = (unsafe { client.as_ref() }) else {
        return std::ptr::null_mut();
    };
    let value = client
        .inner
        .me()
        .map(|user| user_json(&user))
        .unwrap_or(Value::Null);
    into_c_string(value.to_string())
}

/// Нормализует номер и возвращает `+<цифры>` или NULL.
///
/// # Safety
/// `phone` должен быть валидной C-строкой. Результат нужно освободить
/// через `rg_string_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_normalize_phone(phone: *const c_char) -> *mut c_char {
    match crate::json::normalize_phone(&read_string(phone)) {
        Some(phone) => into_c_string(phone),
        None => std::ptr::null_mut(),
    }
}

/// Освобождает строку, полученную из этого C API.
///
/// # Safety
/// `value` должен быть указателем, полученным из функций этого модуля,
/// или NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_string_free(value: *mut c_char) {
    if value.is_null() {
        return;
    }
    // SAFETY: строка создана через CString::into_raw.
    drop(unsafe { CString::from_raw(value) });
}
