//! Тесты ядра без реального TDLib: scripted-транспорт подаёт заранее
//! подготовленные JSON-обновления, как это делал бы TDLib.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::TelegramClient;
use crate::model::{AuthState, ClientConfig, ClientObserver, MessageKind};
use crate::transport::JsonTransport;

struct ScriptedTransport {
    queue: Mutex<VecDeque<String>>,
    wake: Condvar,
    sent: Mutex<Vec<Value>>,
    closed: AtomicBool,
}

impl ScriptedTransport {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            queue: Mutex::new(VecDeque::new()),
            wake: Condvar::new(),
            sent: Mutex::new(Vec::new()),
            closed: AtomicBool::new(false),
        })
    }

    fn push(&self, value: Value) {
        self.queue.lock().unwrap().push_back(value.to_string());
        self.wake.notify_one();
    }

    fn wait_for_request(&self, method: &str) -> Option<Value> {
        wait_until(|| {
            self.sent
                .lock()
                .unwrap()
                .iter()
                .find(|request| request["@type"] == method)
                .cloned()
        })
    }

    fn requests_named(&self, method: &str) -> Vec<Value> {
        self.sent
            .lock()
            .unwrap()
            .iter()
            .filter(|request| request["@type"] == method)
            .cloned()
            .collect()
    }
}

impl JsonTransport for ScriptedTransport {
    fn send(&self, request: &str) {
        if let Ok(value) = serde_json::from_str::<Value>(request) {
            self.sent.lock().unwrap().push(value);
        }
    }

    fn receive(&self, timeout_seconds: f64) -> Option<String> {
        let mut queue = self.queue.lock().unwrap();
        if queue.is_empty() {
            let timeout = Duration::from_millis((timeout_seconds * 1000.0) as u64);
            let (guard, _) = self.wake.wait_timeout(queue, timeout).unwrap();
            queue = guard;
        }
        queue.pop_front()
    }

    fn close(&self) {
        self.closed.store(true, Ordering::Relaxed);
        self.wake.notify_all();
    }
}

#[derive(Clone, Default)]
struct ObserverState {
    auth: Vec<AuthState>,
    chats_changed: usize,
    messages_changed: Vec<i64>,
    topics_changed: Vec<i64>,
    errors: Vec<String>,
}

struct RecordingObserver {
    state: Mutex<ObserverState>,
}

impl RecordingObserver {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(ObserverState::default()),
        })
    }

    fn snapshot(&self) -> ObserverState {
        self.state.lock().unwrap().clone()
    }
}

impl ClientObserver for RecordingObserver {
    fn on_authorization_state(&self, state: AuthState, _hint: String) {
        self.state.lock().unwrap().auth.push(state);
    }

    fn on_chats_changed(&self) {
        self.state.lock().unwrap().chats_changed += 1;
    }

    fn on_messages_changed(&self, chat_id: i64) {
        self.state.lock().unwrap().messages_changed.push(chat_id);
    }

    fn on_topics_changed(&self, chat_id: i64) {
        self.state.lock().unwrap().topics_changed.push(chat_id);
    }

    fn on_error(&self, message: String) {
        self.state.lock().unwrap().errors.push(message);
    }
}

fn wait_until<T>(mut predicate: impl FnMut() -> Option<T>) -> Option<T> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if let Some(value) = predicate() {
            return Some(value);
        }
        if Instant::now() >= deadline {
            return None;
        }
        thread::sleep(Duration::from_millis(5));
    }
}

fn config() -> ClientConfig {
    ClientConfig {
        api_id: 12345,
        api_hash: "test_hash".to_owned(),
        database_directory: "/tmp/rustgram-test".to_owned(),
        plugins_directory: "/tmp/rustgram-test-plugins".to_owned(),
        system_language_code: "ru".to_owned(),
        device_model: "Test".to_owned(),
        system_version: "iOS 16.0".to_owned(),
        application_version: "0.1".to_owned(),
    }
}

fn auth_update(name: &str) -> Value {
    json!({
        "@type": "updateAuthorizationState",
        "authorization_state": {"@type": name, "code_info": {"text": "Код из SMS"}}
    })
}

fn chat(id: i64, title: &str, order: i64) -> Value {
    json!({
        "@type": "chat",
        "id": id.to_string(),
        "title": title,
        "unread_count": 2,
        "type": {"@type": "chatTypePrivate"},
        "positions": [{
            "@type": "chatPosition",
            "list": {"@type": "chatListMain"},
            "order": order.to_string()
        }],
        "last_message": {
            "@type": "message",
            "content": {"@type": "messageText", "text": {"text": "Привет"}}
        }
    })
}

fn message(id: i64, chat_id: i64, text: &str, outgoing: bool) -> Value {
    json!({
        "@type": "message",
        "id": id,
        "chat_id": chat_id.to_string(),
        "sender_id": {"@type": "messageSenderUser", "user_id": 7},
        "date": 1700000000,
        "is_outgoing": outgoing,
        "content": {"@type": "messageText", "text": {"text": text}}
    })
}

fn forum_chat(id: i64, title: &str, order: i64) -> Value {
    let mut value = chat(id, title, order);
    value["view_as_topics"] = json!(true);
    value
}

fn forum_topic(chat_id: i64, id: i64, name: &str, order: i64, unread: i64) -> Value {
    json!({
        "@type": "forumTopic",
        "info": {
            "@type": "forumTopicInfo",
            "chat_id": chat_id.to_string(),
            "forum_topic_id": id,
            "name": name,
            "is_general": id == 1,
            "is_closed": false
        },
        "last_message": {
            "@type": "message",
            "content": {"@type": "messageText", "text": {"text": "Последнее"}}
        },
        "order": order.to_string(),
        "is_pinned": false,
        "unread_count": unread
    })
}

fn topic_message(id: i64, chat_id: i64, topic_id: i64, text: &str) -> Value {
    let mut value = message(id, chat_id, text, false);
    value["topic_id"] = json!({"@type": "messageTopicForum", "forum_topic_id": topic_id});
    value
}

fn photo_message(id: i64, chat_id: i64, path: &str) -> Value {
    json!({
        "@type": "message",
        "id": id,
        "chat_id": chat_id.to_string(),
        "sender_id": {"@type": "messageSenderUser", "user_id": 7},
        "date": 1700000000,
        "is_outgoing": false,
        "content": {
            "@type": "messagePhoto",
            "photo": {
                "@type": "photo",
                "sizes": [{
                    "@type": "photoSize",
                    "type": "x",
                    "width": 800,
                    "height": 600,
                    "photo": {
                        "@type": "file",
                        "id": 12,
                        "local": {"@type": "localFile", "path": path}
                    }
                }]
            },
            "caption": {
                "@type": "formattedText",
                "text": "Подпись",
                "entities": []
            }
        }
    })
}

fn setup() -> (
    Arc<TelegramClient>,
    Arc<ScriptedTransport>,
    Arc<RecordingObserver>,
) {
    let transport = ScriptedTransport::new();
    let observer = RecordingObserver::new();
    let client = TelegramClient::with_transport(
        config(),
        observer.clone(),
        transport.clone() as Arc<dyn JsonTransport>,
    );
    (client, transport, observer)
}

fn complete_login(transport: &ScriptedTransport, observer: &RecordingObserver) {
    transport.push(auth_update("authorizationStateWaitPhoneNumber"));
    assert!(
        wait_until(|| observer
            .snapshot()
            .auth
            .contains(&AuthState::WaitPhoneNumber)
            .then_some(()))
        .is_some()
    );

    transport.push(auth_update("authorizationStateWaitCode"));
    assert!(
        wait_until(|| observer
            .snapshot()
            .auth
            .contains(&AuthState::WaitCode)
            .then_some(()))
        .is_some()
    );

    transport.push(auth_update("authorizationStateReady"));
    assert!(
        wait_until(|| observer
            .snapshot()
            .auth
            .contains(&AuthState::Ready)
            .then_some(()))
        .is_some()
    );
}

#[test]
fn authorization_flow_sets_parameters_and_notifies_swift() {
    let (client, transport, observer) = setup();

    transport.push(auth_update("authorizationStateWaitTdlibParameters"));
    transport.push(auth_update("authorizationStateWaitEncryptionKey"));

    assert!(
        wait_until(|| {
            let state = observer.snapshot();
            (state.auth.contains(&AuthState::WaitTdlibParameters)
                && state.auth.contains(&AuthState::WaitEncryptionKey))
            .then_some(())
        })
        .is_some()
    );

    let params = transport
        .wait_for_request("setTdlibParameters")
        .expect("setTdlibParameters должен быть отправлен автоматически");
    assert_eq!(params["api_id"], 12345);
    assert_eq!(params["api_hash"], "test_hash");
    // Ключ базы обязателен (bytes в схеме TDLib); пустая строка = без шифрования.
    assert_eq!(params["database_encryption_key"], "");
    assert_eq!(params["use_secret_chats"], false);
    assert_eq!(params["use_file_database"], true);
    assert_eq!(params["use_chat_info_database"], true);
    assert_eq!(params["use_message_database"], true);
    assert_eq!(params["system_version"], "iOS 16.0");
    assert!(
        params["files_directory"]
            .as_str()
            .unwrap()
            .ends_with("/files")
    );
    assert!(
        transport
            .wait_for_request("checkDatabaseEncryptionKey")
            .is_some()
    );

    client.submit_phone("+79991234567".to_owned());
    client.submit_code("12345".to_owned());
    assert!(
        transport
            .wait_for_request("checkAuthenticationCode")
            .is_some()
    );
    let phone = transport
        .requests_named("setAuthenticationPhoneNumber")
        .pop()
        .unwrap();
    assert_eq!(phone["phone_number"], "+79991234567");
    // settings обязателен в схеме; null => значения по умолчанию.
    assert!(phone.get("settings").is_some());
    assert!(phone["settings"].is_null());

    complete_login(&transport, &observer);
    assert_eq!(client.authorization_state(), AuthState::Ready);
    assert!(transport.wait_for_request("getMe").is_some());
    assert!(
        wait_until(|| if transport.requests_named("getChats").is_empty() {
            None
        } else {
            Some(())
        })
        .is_some()
    );
}

#[test]
fn duplicate_auth_state_sends_set_tdlib_parameters_only_once() {
    let (_client, transport, observer) = setup();

    // Сначала ответ на getAuthorizationState, затем такой же update —
    // именно так TDLib может прислать waitTdlibParameters дважды.
    let request = transport.wait_for_request("getAuthorizationState").unwrap();
    transport.push(json!({
        "@type": "authorizationStateWaitTdlibParameters",
        "@extra": request["@extra"].clone()
    }));
    transport.push(auth_update("authorizationStateWaitTdlibParameters"));

    assert!(
        wait_until(|| {
            observer
                .snapshot()
                .auth
                .contains(&AuthState::WaitTdlibParameters)
                .then_some(())
        })
        .is_some()
    );
    assert!(transport.wait_for_request("setTdlibParameters").is_some());
    thread::sleep(Duration::from_millis(100));
    assert_eq!(transport.requests_named("setTdlibParameters").len(), 1);
}

#[test]
fn phone_numbers_are_normalized_to_international_format() {
    use crate::json::normalize_phone;

    assert_eq!(
        normalize_phone("+7 (999) 123-45-67").as_deref(),
        Some("+79991234567")
    );
    assert_eq!(
        normalize_phone("8 999 123 45 67").as_deref(),
        Some("+79991234567")
    );
    assert_eq!(
        normalize_phone("00 44 20 7946 0958").as_deref(),
        Some("+442079460958")
    );
    assert_eq!(
        normalize_phone("442079460958").as_deref(),
        Some("+442079460958")
    );
    assert_eq!(
        normalize_phone("+1 (202) 555-0147").as_deref(),
        Some("+12025550147")
    );
    assert_eq!(
        normalize_phone("  +49 30 123456  ").as_deref(),
        Some("+4930123456")
    );
}

#[test]
fn invalid_phone_numbers_are_rejected() {
    use crate::json::normalize_phone;

    assert_eq!(normalize_phone(""), None);
    assert_eq!(normalize_phone("123"), None);
    assert_eq!(normalize_phone("+0 999 123-45-67"), None);
    assert_eq!(normalize_phone("abc"), None);
    assert_eq!(normalize_phone("+7 999 123-45-67 доб. 1"), None);
    assert_eq!(normalize_phone("+1234567890123456"), None);
}

#[test]
fn submitted_phone_is_normalized_before_sending() {
    let (client, transport, _observer) = setup();
    client.submit_phone("8 (999) 123-45-67".to_owned());

    let request = transport
        .wait_for_request("setAuthenticationPhoneNumber")
        .expect("номер должен быть отправлен");
    assert_eq!(request["phone_number"], "+79991234567");
}

#[test]
fn invalid_phone_shows_error_and_is_not_sent() {
    let (client, transport, observer) = setup();
    client.submit_phone("123".to_owned());

    assert!(
        wait_until(|| observer
            .snapshot()
            .errors
            .iter()
            .any(|error| error.contains("Некорректный номер"))
            .then_some(()))
        .is_some()
    );
    assert!(
        transport
            .requests_named("setAuthenticationPhoneNumber")
            .is_empty()
    );
}

#[test]
fn closing_state_is_not_treated_as_final_closed() {
    let (_client, transport, observer) = setup();
    transport.push(auth_update("authorizationStateClosing"));

    assert!(
        wait_until(|| observer
            .snapshot()
            .auth
            .contains(&AuthState::Closing)
            .then_some(()))
        .is_some()
    );
    thread::sleep(Duration::from_millis(100));
    assert!(!observer.snapshot().auth.contains(&AuthState::Closed));
    assert!(!transport.closed.load(Ordering::Relaxed));
}

#[test]
fn closed_state_stops_the_worker() {
    let (_client, transport, observer) = setup();
    transport.push(auth_update("authorizationStateClosed"));

    assert!(
        wait_until(|| observer
            .snapshot()
            .auth
            .contains(&AuthState::Closed)
            .then_some(()))
        .is_some()
    );
    assert!(
        wait_until(|| transport.closed.load(Ordering::Relaxed).then_some(())).is_some(),
        "после окончательного Closed транспорт должен быть закрыт"
    );
}

#[test]
fn retry_authorization_repeats_current_state_only_on_demand() {
    let (client, transport, _observer) = setup();
    transport.push(auth_update("authorizationStateWaitTdlibParameters"));
    assert!(
        wait_until(|| {
            (transport.requests_named("setTdlibParameters").len() == 1).then_some(())
        })
        .is_some()
    );

    let before = transport.requests_named("getAuthorizationState").len();
    client.retry_authorization();
    let request = wait_until(|| {
        let requests = transport.requests_named("getAuthorizationState");
        (requests.len() > before).then(|| requests.last().cloned().unwrap())
    })
    .expect("getAuthorizationState должен быть отправлен повторно");

    transport.push(json!({
        "@type": "authorizationStateWaitTdlibParameters",
        "@extra": request["@extra"].clone()
    }));
    assert!(
        wait_until(|| {
            (transport.requests_named("setTdlibParameters").len() == 2).then_some(())
        })
        .is_some(),
        "после ручного повтора параметры должны отправиться снова"
    );
}

#[test]
fn set_tdlib_parameters_error_does_not_auto_retry() {
    let (_client, transport, observer) = setup();
    transport.push(auth_update("authorizationStateWaitTdlibParameters"));
    let request = transport
        .wait_for_request("setTdlibParameters")
        .expect("параметры должны быть отправлены");

    transport.push(json!({
        "@type": "error",
        "code": 400,
        "message": "Unexpected setTdlibParameters",
        "@extra": request["@extra"].clone()
    }));

    assert!(
        wait_until(|| observer
            .snapshot()
            .errors
            .iter()
            .any(|error| error.contains("инициализировать"))
            .then_some(()))
        .is_some()
    );
    thread::sleep(Duration::from_millis(150));
    assert_eq!(transport.requests_named("setTdlibParameters").len(), 1);
}

#[test]
fn chats_and_messages_are_cached_and_exposed_as_snapshots() {
    let (client, transport, observer) = setup();
    complete_login(&transport, &observer);

    // getMe и getChats приходят после состояния Ready.
    let get_me = transport.wait_for_request("getMe").unwrap();
    let extra = get_me["@extra"].as_str().unwrap();
    transport.push(json!({
        "@type": "user", "@extra": extra, "id": 7,
        "first_name": "Аня", "last_name": "Петрова", "username": "anya"
    }));

    transport.push(json!({
        "@type": "updateNewChat",
        "chat": chat(-1001234567890, "Первый чат", 42)
    }));
    transport.push(json!({
        "@type": "updateNewChat",
        "chat": chat(-1001234567891, "Второй чат", 7)
    }));

    assert!(
        wait_until(|| {
            let chats = client.chats();
            if chats.len() == 2 { Some(chats) } else { None }
        })
        .is_some()
    );

    let chats = client.chats();
    assert_eq!(chats[0].id, -1001234567890);
    assert_eq!(chats[0].title, "Первый чат");
    assert_eq!(chats[0].last_message.as_deref(), Some("Привет"));
    assert_eq!(chats[0].unread_count, 2);

    transport.push(json!({
        "@type": "updateNewMessage",
        "message": message(10, -1001234567890, "Привет", false)
    }));
    transport.push(json!({
        "@type": "updateNewMessage",
        "message": message(11, -1001234567890, "Пока", true)
    }));

    assert!(
        wait_until(|| {
            let messages = client.messages(-1001234567890, 0, 10);
            if messages.len() == 2 {
                Some(messages)
            } else {
                None
            }
        })
        .is_some()
    );

    let messages = client.messages(-1001234567890, 0, 10);
    assert_eq!(messages[0].text, "Привет");
    assert_eq!(messages[0].sender_name, "Аня Петрова");
    assert!(messages[1].is_outgoing);
}

#[test]
fn sending_message_shows_pending_then_replaces_it_with_real_id() {
    let (client, transport, observer) = setup();
    complete_login(&transport, &observer);

    transport.push(json!({
        "@type": "updateNewChat",
        "chat": chat(-1001234567890, "Чат", 1)
    }));
    assert!(wait_until(|| (!client.chats().is_empty()).then_some(())).is_some());

    client.send_message(-1001234567890, 0, "Тестовое сообщение".to_owned(), 0);
    let pending = wait_until(|| {
        let messages = client.messages(-1001234567890, 0, 10);
        messages
            .iter()
            .find(|message| message.text == "Тестовое сообщение" && message.is_pending)
            .map(|message| message.id)
    })
    .expect("локальное сообщение должно появиться сразу");
    assert!(pending < 0);

    let send_request = transport
        .wait_for_request("sendMessage")
        .expect("sendMessage должен быть отправлен");
    let content = &send_request["input_message_content"];
    assert_eq!(content["@type"], "inputMessageText");
    assert_eq!(content["text"]["text"], "Тестовое сообщение");
    assert_eq!(send_request["chat_id"], "-1001234567890");

    transport.push(json!({
        "@type": "updateMessageSendSucceeded",
        "old_message_id": pending,
        "message": message(99, -1001234567890, "Тестовое сообщение", true)
    }));

    assert!(
        wait_until(|| {
            let messages = client.messages(-1001234567890, 0, 10);
            if messages.len() == 1 && messages[0].id == 99 && !messages[0].is_pending {
                Some(())
            } else {
                None
            }
        })
        .is_some()
    );

    assert!(
        observer
            .snapshot()
            .messages_changed
            .contains(&-1001234567890)
    );
}

#[test]
fn chat_updates_apply_position_preview_and_read_state() {
    let (client, transport, observer) = setup();
    complete_login(&transport, &observer);

    transport.push(json!({
        "@type": "updateNewChat",
        "chat": chat(-1001234567890, "Чат", 5)
    }));
    assert!(wait_until(|| (client.chats().len() == 1).then_some(())).is_some());

    transport.push(json!({
        "@type": "updateChatPosition",
        "chat_id": "-1001234567890",
        "position": {
            "@type": "chatPosition",
            "list": {"@type": "chatListMain"},
            "order": "42"
        }
    }));
    assert!(
        wait_until(|| (client.chats()[0].order == 42).then_some(())).is_some(),
        "updateChatPosition должен менять порядок чата"
    );

    transport.push(json!({
        "@type": "updateChatLastMessage",
        "chat_id": "-1001234567890",
        "last_message": message(50, -1001234567890, "Новое", false),
        "positions": [{
            "@type": "chatPosition",
            "list": {"@type": "chatListMain"},
            "order": "77"
        }]
    }));
    assert!(
        wait_until(|| {
            let chats = client.chats();
            (chats[0].order == 77 && chats[0].last_message.as_deref() == Some("Новое"))
                .then_some(())
        })
        .is_some(),
        "updateChatLastMessage должен обновлять превью и порядок"
    );

    transport.push(json!({
        "@type": "updateChatReadInbox",
        "chat_id": "-1001234567890",
        "unread_count": 0
    }));
    assert!(
        wait_until(|| (client.chats()[0].unread_count == 0).then_some(())).is_some(),
        "updateChatReadInbox должен сбрасывать счётчик"
    );
}

#[test]
fn failed_send_removes_only_the_failed_local_message() {
    let (client, transport, observer) = setup();
    complete_login(&transport, &observer);

    transport.push(json!({
        "@type": "updateNewChat",
        "chat": chat(-1001234567890, "Чат", 1)
    }));
    assert!(wait_until(|| (!client.chats().is_empty()).then_some(())).is_some());

    client.send_message(-1001234567890, 0, "первое".to_owned(), 0);
    client.send_message(-1001234567890, 0, "второе".to_owned(), 0);
    assert!(
        wait_until(|| {
            let messages = client.messages(-1001234567890, 0, 10);
            (messages.len() == 2).then_some(())
        })
        .is_some()
    );

    let requests = transport.requests_named("sendMessage");
    assert_eq!(requests.len(), 2);
    let failed = requests.last().unwrap();
    transport.push(json!({
        "@type": "error",
        "code": 400,
        "message": "Bad Request",
        "@extra": failed["@extra"].clone()
    }));

    assert!(
        wait_until(|| {
            let messages = client.messages(-1001234567890, 0, 10);
            (messages.len() == 1).then_some(messages)
        })
        .is_some(),
        "должно остаться только успешное сообщение"
    );
    let messages = client.messages(-1001234567890, 0, 10);
    assert_eq!(messages[0].text, "первое");
    assert!(messages[0].is_pending);
    assert!(
        observer
            .snapshot()
            .errors
            .iter()
            .any(|e| e.contains("отправить"))
    );
}

#[test]
fn opening_chat_marks_incoming_messages_read() {
    let (client, transport, observer) = setup();
    complete_login(&transport, &observer);

    transport.push(json!({
        "@type": "updateNewChat",
        "chat": chat(-1001234567890, "Чат", 1)
    }));
    assert!(wait_until(|| (!client.chats().is_empty()).then_some(())).is_some());

    client.open_chat(-1001234567890, 0);
    let request = transport
        .wait_for_request("getChatHistory")
        .expect("getChatHistory должен быть отправлен");
    transport.push(json!({
        "@type": "messages",
        "@extra": request["@extra"].clone(),
        "total_count": 2,
        "messages": [
            message(21, -1001234567890, "второе", false),
            message(20, -1001234567890, "первое", false)
        ]
    }));

    let view = transport
        .wait_for_request("viewMessages")
        .expect("viewMessages должен быть отправлен после истории");
    let ids = view["message_ids"].as_array().unwrap();
    assert_eq!(ids.len(), 2);
    // source обязателен; для обычного чата — история чата.
    assert_eq!(view["source"]["@type"], "messageSourceChatHistory");
    assert_eq!(view["force_read"], true);
    assert_eq!(client.chats()[0].unread_count, 0);
}

#[test]
fn load_chats_requests_next_page_after_last_cached_chat() {
    let (client, transport, observer) = setup();
    complete_login(&transport, &observer);

    // Сбрасываем флаг загрузки, отвечая на первоначальный getChats.
    let initial = transport
        .wait_for_request("getChats")
        .expect("первый getChats должен быть отправлен");
    transport.push(json!({
        "@type": "chats",
        "@extra": initial["@extra"].clone(),
        "chat_ids": []
    }));

    transport.push(json!({
        "@type": "updateNewChat",
        "chat": chat(-1001, "Свежий", 10)
    }));
    transport.push(json!({
        "@type": "updateNewChat",
        "chat": chat(-1002, "Старый", 5)
    }));
    assert!(
        wait_until(|| (client.chats().len() == 2).then_some(())).is_some(),
        "оба чата должны попасть в кеш"
    );

    // Вызываем загрузку ещё раз — лимит должен вырасти на размер страницы,
    // а удалённых из схемы полей offset_* быть не должно.
    client.load_chats();
    let requests = transport.requests_named("getChats");
    let next = requests.last().unwrap();
    assert!(
        next.get("offset_order").is_none(),
        "offset_order удалён из схемы getChats"
    );
    assert!(
        next.get("offset_chat_id").is_none(),
        "offset_chat_id удалён из схемы getChats"
    );
    assert_eq!(next["chat_list"]["@type"], "chatListMain");
    // 2 чата в кеше + 50 размер страницы.
    assert_eq!(next["limit"], 52);
}

#[test]
fn register_user_request_matches_tdlib_schema() {
    let (client, transport, observer) = setup();

    transport.push(auth_update("authorizationStateWaitRegistration"));
    assert!(
        wait_until(|| observer
            .snapshot()
            .auth
            .contains(&AuthState::WaitRegistration)
            .then_some(()))
        .is_some()
    );

    client.register_user("Иван".to_owned(), "Петров".to_owned());
    let request = transport
        .wait_for_request("registerUser")
        .expect("registerUser должен быть отправлен");
    assert_eq!(request["first_name"], "Иван");
    assert_eq!(request["last_name"], "Петров");
    // disable_notification обязателен в схеме TDLib.
    assert_eq!(request["disable_notification"], false);
}

#[test]
fn archived_chats_request_matches_tdlib_schema() {
    let (client, transport, observer) = setup();
    complete_login(&transport, &observer);

    client.load_archived_chats();
    let request = transport
        .wait_for_request("getChats")
        .expect("getChats должен быть отправлен");
    // Фильтр по архиву и обязательный limit; без удалённых offset-полей.
    assert!(request.get("offset_order").is_none());
    assert!(request.get("offset_chat_id").is_none());
    // Первый запрос — основной список (chatListMain), архив приходит вторым.
    let requests = transport.requests_named("getChats");
    let archive = requests
        .iter()
        .find(|request| request["chat_list"]["@type"] == "chatListArchive")
        .expect("архивный getChats должен быть отправлен")
        .clone();
    assert!(archive.get("offset_order").is_none());
    assert!(archive["limit"].as_i64().unwrap() > 0);
}

#[test]
fn presence_from_user_is_exposed_on_private_chat() {
    let (client, transport, observer) = setup();
    complete_login(&transport, &observer);

    // Личный чат: chatTypePrivate несёт user_id собеседника.
    transport.push(json!({
        "@type": "updateNewChat",
        "chat": {
            "@type": "chat",
            "id": "777",
            "title": "Аня",
            "unread_count": 0,
            "type": {"@type": "chatTypePrivate", "user_id": "42"},
            "positions": [{
                "@type": "chatPosition",
                "list": {"@type": "chatListMain"},
                "order": "9"
            }],
            "last_message": {
                "@type": "message",
                "content": {"@type": "messageText", "text": {"text": "Привет"}}
            }
        }
    }));
    assert!(
        wait_until(|| (!client.chats().is_empty()).then_some(())).is_some(),
        "личный чат должен попасть в кеш"
    );

    // Пользователь ещё не кеширован: движок сам запрашивает getUser.
    let request = transport
        .wait_for_request("getUser")
        .expect("getUser должен быть отправлен для присутствия");
    assert_eq!(request["user_id"], "42");
    transport.push(json!({
        "@type": "user", "@extra": request["@extra"].clone(),
        "id": 42, "first_name": "Аня", "last_name": "Петрова",
        "status": {"@type": "userStatusOnline"}
    }));
    assert!(
        wait_until(|| (client.chats()[0].presence == "online").then_some(())).is_some(),
        "присутствие из getUser должно попасть в чат"
    );

    // Живое обновление присутствия — updateUserStatus.
    transport.push(json!({
        "@type": "updateUserStatus",
        "user_id": "42",
        "status": {"@type": "userStatusRecently"}
    }));
    assert!(
        wait_until(|| (client.chats()[0].presence == "recently").then_some(())).is_some(),
        "updateUserStatus должен обновлять присутствие чата"
    );

    // Групповой чат не должен получать присутствие.
    transport.push(json!({
        "@type": "updateNewChat",
        "chat": chat(-100999, "Группа", 3)
    }));
    assert!(wait_until(|| (client.chats().len() == 2).then_some(())).is_some());
    let group = client
        .chats()
        .into_iter()
        .find(|chat| chat.id == -100999)
        .unwrap();
    assert_eq!(group.presence, "");
}

#[test]
fn chat_history_response_is_merged_into_cache() {
    let (client, transport, observer) = setup();
    complete_login(&transport, &observer);

    client.open_chat(-1001234567890, 0);
    let request = transport
        .wait_for_request("getChatHistory")
        .expect("getChatHistory должен быть отправлен");
    let extra = request["@extra"].as_str().unwrap();

    // TDLib отдаёт историю в обратном хронологическом порядке.
    transport.push(json!({
        "@type": "messages",
        "@extra": extra,
        "total_count": 2,
        "messages": [
            message(21, -1001234567890, "второе", false),
            message(20, -1001234567890, "первое", false)
        ]
    }));

    assert!(
        wait_until(|| {
            let messages = client.messages(-1001234567890, 0, 10);
            if messages.len() == 2 {
                Some(messages)
            } else {
                None
            }
        })
        .is_some()
    );

    let messages = client.messages(-1001234567890, 0, 10);
    assert_eq!(messages[0].text, "первое");
    assert_eq!(messages[1].text, "второе");
}

#[test]
fn photo_message_exposes_media_metadata() {
    let (client, transport, observer) = setup();
    complete_login(&transport, &observer);

    transport.push(json!({
        "@type": "updateNewMessage",
        "message": photo_message(30, -1001234567890, "/tmp/photo.jpg")
    }));

    let message = wait_until(|| {
        let messages = client.messages(-1001234567890, 0, 10);
        messages.first().cloned()
    })
    .expect("фото должно попасть в кеш");

    assert_eq!(message.kind, MessageKind::Photo);
    assert_eq!(message.media_path.as_deref(), Some("/tmp/photo.jpg"));
    assert_eq!(message.text, "📷 Фото: Подпись");
    assert_eq!(message.width, 800);
    assert_eq!(message.height, 600);
    assert_eq!(message.media_file_id, 12);
    assert!(!message.is_pending);
    // Файл уже на диске — повторно скачивать не нужно.
    assert!(transport.requests_named("downloadFile").is_empty());
}

#[test]
fn media_without_local_file_is_downloaded_and_update_file_sets_path() {
    let (client, transport, observer) = setup();
    complete_login(&transport, &observer);

    transport.push(json!({
        "@type": "updateNewMessage",
        "message": photo_message(31, -1001234567890, "")
    }));

    let request = transport
        .wait_for_request("downloadFile")
        .expect("для нескачанного фото должен быть запрошен downloadFile");
    assert_eq!(request["file_id"], 12);

    assert!(
        wait_until(|| {
            let messages = client.messages(-1001234567890, 0, 10);
            (messages.len() == 1 && messages[0].media_path.is_none()).then_some(())
        })
        .is_some()
    );

    transport.push(json!({
        "@type": "updateFile",
        "file": {
            "@type": "file",
            "id": 12,
            "local": {"@type": "localFile", "path": "/tmp/downloaded.jpg"}
        }
    }));

    assert!(
        wait_until(|| {
            let messages = client.messages(-1001234567890, 0, 10);
            (messages[0].media_path.as_deref() == Some("/tmp/downloaded.jpg")).then_some(())
        })
        .is_some(),
        "updateFile должен обновить путь к медиа"
    );
    assert!(
        observer
            .snapshot()
            .messages_changed
            .contains(&-1001234567890)
    );
}

#[test]
fn document_and_voice_messages_are_classified() {
    use std::collections::HashMap;

    let users = HashMap::new();
    let chats = HashMap::new();

    let document = json!({
        "@type": "message",
        "id": 40,
        "chat_id": "42",
        "date": 1700000000,
        "content": {
            "@type": "messageDocument",
            "document": {
                "@type": "document",
                "file_name": "report.pdf",
                "document": {
                    "@type": "file",
                    "id": 33,
                    "local": {"@type": "localFile", "path": "/tmp/report.pdf"}
                }
            },
            "caption": {"@type": "formattedText", "text": "Отчёт", "entities": []}
        }
    });
    let parsed = crate::json::parse_message(&document, &users, &chats);
    assert_eq!(parsed.kind, MessageKind::Document);
    assert_eq!(parsed.text, "📄 Документ: Отчёт");
    assert_eq!(parsed.file_name.as_deref(), Some("report.pdf"));
    assert_eq!(parsed.media_path.as_deref(), Some("/tmp/report.pdf"));
    assert_eq!(parsed.media_file_id, 33);

    let voice = json!({
        "@type": "message",
        "id": 41,
        "chat_id": "42",
        "date": 1700000000,
        "content": {
            "@type": "messageVoiceNote",
            "voice_note": {
                "@type": "voiceNote",
                "duration": 7,
                "voice": {
                    "@type": "file",
                    "id": 44,
                    "local": {"@type": "localFile", "path": ""}
                }
            }
        }
    });
    let parsed = crate::json::parse_message(&voice, &users, &chats);
    assert_eq!(parsed.kind, MessageKind::Voice);
    assert_eq!(parsed.text, "🎤 Голосовое сообщение");
    assert_eq!(parsed.duration, 7);
    assert_eq!(parsed.media_file_id, 44);
    assert!(parsed.media_path.is_none());
}

#[test]
fn sending_photo_shows_local_preview_and_uses_input_file_local() {
    let (client, transport, observer) = setup();
    complete_login(&transport, &observer);

    let directory = std::env::temp_dir().join(format!(
        "rustgram-photo-{}-{:?}",
        std::process::id(),
        thread::current().id()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("photo.jpg");
    std::fs::write(&path, b"fake jpeg").unwrap();
    let path_string = path.to_string_lossy().into_owned();

    client.send_photo(
        -1001234567890,
        0,
        path_string.clone(),
        "Подпись".to_owned(),
        0,
    );

    let request = transport
        .wait_for_request("sendMessage")
        .expect("sendMessage с фото должен быть отправлен");
    let content = &request["input_message_content"];
    assert_eq!(content["@type"], "inputMessagePhoto");
    assert_eq!(content["photo"]["@type"], "inputFileLocal");
    assert_eq!(content["photo"]["path"], path_string);
    assert_eq!(content["caption"]["text"], "Подпись");

    let messages = client.messages(-1001234567890, 0, 10);
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].kind, MessageKind::Photo);
    assert_eq!(
        messages[0].media_path.as_deref(),
        Some(path_string.as_str())
    );
    assert_eq!(messages[0].text, "Подпись");
    assert!(messages[0].is_pending);

    std::fs::remove_dir_all(&directory).ok();
}

#[test]
fn sending_missing_file_reports_error_without_local_message() {
    let (client, transport, observer) = setup();
    complete_login(&transport, &observer);

    client.send_document(
        -1001234567890,
        0,
        "/tmp/rustgram-does-not-exist.pdf".to_owned(),
        String::new(),
        0,
    );

    assert!(
        wait_until(|| observer
            .snapshot()
            .errors
            .iter()
            .any(|error| error.contains("Файл не найден"))
            .then_some(()))
        .is_some()
    );
    assert!(transport.requests_named("sendMessage").is_empty());
    assert!(client.messages(-1001234567890, 0, 10).is_empty());
}

#[test]
fn profile_exposes_phone_and_downloads_avatar() {
    let (client, transport, observer) = setup();
    complete_login(&transport, &observer);

    let get_me = transport
        .wait_for_request("getMe")
        .expect("getMe должен быть отправлен после Ready");
    transport.push(json!({
        "@type": "user",
        "@extra": get_me["@extra"].clone(),
        "id": 7,
        "first_name": "Аня",
        "last_name": "Петрова",
        "username": "anya",
        "phone_number": "+79991234567",
        "profile_photo": {
            "@type": "profilePhoto",
            "id": "100",
            "small": {
                "@type": "file",
                "id": 70,
                "local": {"@type": "localFile", "path": ""}
            },
            "big": {
                "@type": "file",
                "id": 77,
                "local": {"@type": "localFile", "path": ""}
            }
        }
    }));

    let me = wait_until(|| client.me()).expect("профиль должен появиться");
    assert_eq!(me.phone_number, "+79991234567");
    assert_eq!(me.photo_file_id, 77);
    assert!(me.photo_path.is_none());

    let download = transport
        .wait_for_request("downloadFile")
        .expect("аватар должен скачиваться");
    assert_eq!(download["file_id"], 77);

    transport.push(json!({
        "@type": "updateFile",
        "file": {
            "@type": "file",
            "id": 77,
            "local": {"@type": "localFile", "path": "/tmp/avatar.jpg"}
        }
    }));

    assert!(
        wait_until(|| {
            client
                .me()
                .filter(|me| me.photo_path.as_deref() == Some("/tmp/avatar.jpg"))
                .map(|_| ())
        })
        .is_some(),
        "updateFile должен обновить аватар профиля"
    );

    // Повторный запрос профиля тоже работает.
    let before = transport.requests_named("getMe").len();
    client.refresh_me();
    assert!(
        wait_until(|| { (transport.requests_named("getMe").len() > before).then_some(()) })
            .is_some()
    );
}

#[test]
fn empty_history_page_marks_history_exhausted() {
    let (client, transport, observer) = setup();
    complete_login(&transport, &observer);

    client.open_chat(-1001234567890, 0);
    let request = transport
        .wait_for_request("getChatHistory")
        .expect("getChatHistory должен быть отправлен");
    transport.push(json!({
        "@type": "messages",
        "@extra": request["@extra"].clone(),
        "total_count": 0,
        "messages": []
    }));

    assert!(
        wait_until(|| (!client.has_more_history(-1001234567890, 0)).then_some(())).is_some(),
        "пустая страница должна помечать историю как исчерпанную"
    );

    let before = transport.requests_named("getChatHistory").len();
    client.load_history(-1001234567890, 0, 10);
    thread::sleep(Duration::from_millis(100));
    assert_eq!(
        transport.requests_named("getChatHistory").len(),
        before,
        "после конца истории новые запросы не отправляются"
    );
    assert!(
        observer
            .snapshot()
            .messages_changed
            .contains(&-1001234567890),
        "Swift всё равно должен получить уведомление, чтобы снять спиннер"
    );
}

#[test]
fn forum_topics_are_loaded_and_exposed() {
    let (client, transport, observer) = setup();
    complete_login(&transport, &observer);

    transport.push(json!({
        "@type": "updateNewChat",
        "chat": forum_chat(-1009876543210, "Форум", 10)
    }));
    let chat = wait_until(|| client.chats().first().cloned()).expect("форум-чат должен появиться");
    assert!(chat.is_forum);

    client.load_topics(-1009876543210);
    let request = transport
        .wait_for_request("getForumTopics")
        .expect("getForumTopics должен быть отправлен");
    assert_eq!(request["chat_id"], "-1009876543210");

    transport.push(json!({
        "@type": "forumTopics",
        "@extra": request["@extra"].clone(),
        "total_count": 2,
        "topics": [
            forum_topic(-1009876543210, 1, "General", 20, 3),
            forum_topic(-1009876543210, 55, "Новости", 10, 0)
        ],
        "next_offset_date": 0,
        "next_offset_message_id": 0,
        "next_offset_forum_topic_id": 0
    }));

    let topics = wait_until(|| {
        let topics = client.topics(-1009876543210);
        (topics.len() == 2).then_some(topics)
    })
    .expect("топики должны появиться");
    assert_eq!(topics[0].id, 1);
    assert_eq!(topics[0].name, "General");
    assert_eq!(topics[0].unread_count, 3);
    assert!(topics[0].is_general);
    assert_eq!(topics[1].id, 55);
    assert_eq!(topics[1].name, "Новости");
    assert!(observer.snapshot().topics_changed.contains(&-1009876543210));

    // Переключение режима отображения форума обновляет флаг в кеше.
    transport.push(json!({
        "@type": "updateChatViewAsTopics",
        "chat_id": "-1009876543210",
        "view_as_topics": false
    }));
    assert!(
        wait_until(|| {
            client
                .chats()
                .first()
                .filter(|chat| !chat.is_forum)
                .map(|_| ())
        })
        .is_some(),
        "updateChatViewAsTopics должен обновить is_forum"
    );
}

#[test]
fn topic_history_is_isolated_and_sent_with_topic_id() {
    let (client, transport, observer) = setup();
    complete_login(&transport, &observer);

    client.open_chat(-1009876543210, 55);
    let request = transport
        .wait_for_request("getForumTopicHistory")
        .expect("для топика нужен getForumTopicHistory");
    assert_eq!(request["forum_topic_id"], 55);

    transport.push(json!({
        "@type": "messages",
        "@extra": request["@extra"].clone(),
        "total_count": 1,
        "messages": [
            topic_message(100, -1009876543210, 55, "в топике")
        ]
    }));

    let messages = wait_until(|| {
        let messages = client.messages(-1009876543210, 55, 10);
        (!messages.is_empty()).then_some(messages)
    })
    .expect("сообщение топика должно попасть в кеш");
    assert_eq!(messages[0].topic_id, 55);
    assert_eq!(messages[0].text, "в топике");
    // Для форум-топика viewMessages получает свою вариацию MessageSource.
    let view = transport
        .wait_for_request("viewMessages")
        .expect("viewMessages для топика должен быть отправлен");
    assert_eq!(view["source"]["@type"], "messageSourceForumTopicHistory");
    assert!(
        client.messages(-1009876543210, 0, 10).is_empty(),
        "сообщения топика не должны попадать в общий чат"
    );

    client.send_message(-1009876543210, 55, "ответ".to_owned(), 0);
    let send = transport
        .wait_for_request("sendMessage")
        .expect("sendMessage должен быть отправлен");
    assert_eq!(send["topic_id"]["@type"], "messageTopicForum");
    assert_eq!(send["topic_id"]["forum_topic_id"], 55);
    assert_eq!(
        client
            .messages(-1009876543210, 55, 10)
            .last()
            .unwrap()
            .topic_id,
        55
    );
}
