//! Приём обновлений TDLib, кеш чатов/сообщений и автоматическая
//! обработка авторизации. Все изменения состояния публикуются в `ClientObserver`.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

use crate::json as j;
use crate::model::{
    AuthState, ChatInfo, ClientConfig, ClientObserver, GiftInfo, MessageInfo, MessageKind,
    ReceivedGiftInfo, TopicInfo, UserInfo,
};
use crate::plugin::PluginManager;
use crate::transport::JsonTransport;

/// Ключ переписки: чат + форум-топик (0 — обычный чат).
type ConversationId = (i64, i32);

/// Размер страницы основного списка чатов (getChats/loadChats).
const CHATS_PAGE_SIZE: i64 = 50;
/// Размер страницы архива (chatListArchive).
const ARCHIVE_PAGE_SIZE: i64 = 100;

#[derive(Clone, Copy, Default)]
struct HistoryState {
    loading: bool,
    exhausted: bool,
}

#[derive(Clone, Copy, Default)]
struct TopicsState {
    loading: bool,
    exhausted: bool,
    offset_date: i32,
    offset_message_id: i64,
    offset_topic_id: i32,
}

#[derive(Default)]
struct State {
    auth: AuthState,
    /// Последнее состояние, на которое уже отправлена реакция. Нужно, потому
    /// что TDLib присылает waitTdlibParameters и в ответ на getAuthorizationState,
    /// и отдельным updateAuthorizationState — второй запрос был бы «Unexpected».
    last_handled_auth: Option<AuthState>,
    hint: String,
    chats: HashMap<i64, ChatInfo>,
    messages: HashMap<ConversationId, Vec<MessageInfo>>,
    history: HashMap<ConversationId, HistoryState>,
    topics: HashMap<i64, Vec<TopicInfo>>,
    topics_state: HashMap<i64, TopicsState>,
    users: HashMap<i64, UserInfo>,
    me: Option<UserInfo>,
    /// Результаты последнего поиска сообщений в открытом чате.
    search_results: Vec<MessageInfo>,
    pinned_messages: HashMap<i64, MessageInfo>,
    contacts: Vec<UserInfo>,
    gifts: Vec<GiftInfo>,
    received_gifts: Vec<ReceivedGiftInfo>,
}

enum Pending {
    GetChat,
    GetChats,
    LoadChats,
    SetTdlibParameters,
    GetChatHistory {
        chat_id: i64,
        topic_id: i32,
        mark_read: bool,
    },
    GetForumTopics {
        chat_id: i64,
    },
    GetMe,
    GetMeFull {
        user_id: i64,
    },
    RefreshMe,
    SendMessage {
        local_id: i64,
    },
    SearchMessages {
        chat_id: i64,
    },
    GetPinnedMessage {
        chat_id: i64,
    },
    GetContacts,
    GetMessage {
        chat_id: i64,
    },
    GetAvailableGifts,
    GetReceivedGifts,
    GetUser {
        user_id: i64,
    },
    Ignore,
}

pub(crate) struct ClientInner {
    transport: Arc<dyn JsonTransport>,
    config: ClientConfig,
    pub(crate) observer: Arc<dyn ClientObserver>,
    /// Плагины exteraGram: выделенный поток, все вызовы через ручку.
    pub(crate) plugins: PluginManager,
    state: Mutex<State>,
    pending: Mutex<HashMap<u64, Pending>>,
    next_request_id: AtomicU64,
    next_local_id: AtomicI64,
    closed: AtomicBool,
    chats_loading: AtomicBool,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl ClientInner {
    pub(crate) fn new(
        config: ClientConfig,
        observer: Arc<dyn ClientObserver>,
        transport: Arc<dyn JsonTransport>,
    ) -> Arc<Self> {
        let inner = Arc::new(Self {
            transport,
            plugins: PluginManager::new(config.plugins_directory.clone()),
            config,
            observer,
            state: Mutex::new(State::default()),
            pending: Mutex::new(HashMap::new()),
            next_request_id: AtomicU64::new(1),
            // Локальные сообщения имеют отрицательный id.
            next_local_id: AtomicI64::new(-1),
            closed: AtomicBool::new(false),
            chats_loading: AtomicBool::new(false),
            worker: Mutex::new(None),
        });
        inner.start();
        inner
    }

    fn start(self: &Arc<Self>) {
        // Первый запрос заставляет TDLib начать отправлять updateAuthorizationState.
        self.send_request("getAuthorizationState", Map::new(), Pending::Ignore);
        let worker_weak = Arc::downgrade(self);
        let transport_weak = worker_weak.clone();
        let handle = thread::Builder::new()
            .name("rustgram-tdlib".to_owned())
            .spawn(move || {
                while let Some(inner) = worker_weak.upgrade() {
                    if inner.closed.load(Ordering::Relaxed) {
                        break;
                    }
                    match inner.transport.receive(0.25) {
                        Some(raw) => match serde_json::from_str::<Value>(&raw) {
                            Ok(value) => inner.handle(value),
                            Err(error) => inner
                                .observer
                                .on_error(format!("Не удалось разобрать ответ TDLib: {error}")),
                        },
                        None => continue,
                    }
                }
                // Уничтожаем TDLib-клиент только после выхода из receive,
                // иначе destroy может гоняться с незавершённым receive.
                if let Some(inner) = transport_weak.upgrade() {
                    inner.transport.close();
                }
            })
            .expect("не удалось запустить поток TDLib");
        *self.worker.lock().unwrap() = Some(handle);
    }

    pub(crate) fn close(&self) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        self.send_request_raw(json!({"@type": "close"}));

        let handle = self.worker.lock().unwrap().take();
        if let Some(handle) = handle
            && thread::current().id() != handle.thread().id()
        {
            // Поток сам вызовет transport.close() после выхода из цикла.
            let _ = handle.join();
        }
    }

    fn send_request(&self, method: &str, params: Map<String, Value>, pending: Pending) {
        let id = self.next_request_id.fetch_add(1, Ordering::Relaxed);
        let mut body = Map::new();
        body.insert("@type".to_owned(), Value::String(method.to_owned()));
        body.extend(params);
        body.insert("@extra".to_owned(), Value::String(id.to_string()));
        if let Ok(mut map) = self.pending.lock() {
            map.insert(id, pending);
        }
        self.send_request_raw(Value::Object(body));
    }

    fn send_request_raw(&self, body: Value) {
        if self.closed.load(Ordering::Relaxed) && j::type_of(&body) != "close" {
            return;
        }
        self.transport.send(&body.to_string());
    }

    fn take_pending(&self, value: &Value) -> Option<Pending> {
        value
            .get("@extra")
            .and_then(Value::as_str)
            .and_then(|text| text.parse::<u64>().ok())
            .and_then(|id| self.pending.lock().ok()?.remove(&id))
    }

    fn handle(&self, value: Value) {
        let kind = j::type_of(&value).to_owned();
        let pending = self.take_pending(&value);

        if kind == "error" {
            self.handle_error(&value, pending);
            return;
        }

        if kind.starts_with("update") {
            self.handle_update(&kind, &value);
            return;
        }

        // `getAuthorizationState` возвращает объект authorizationState*, а не update.
        if kind.starts_with("authorizationState") {
            self.handle_auth_state(&value);
            return;
        }

        match pending {
            Some(Pending::GetChat) => {
                if j::type_of(&value) == "chat" && self.apply_chat(&value) {
                    self.observer.on_chats_changed();
                }
            }
            Some(Pending::GetChats) => {
                self.chats_loading.store(false, Ordering::Release);
                let ids: Vec<i64> = value
                    .get("chat_ids")
                    .and_then(Value::as_array)
                    .map(|items| items.iter().filter_map(j::value_i64).collect())
                    .unwrap_or_default();
                for chat_id in ids {
                    self.send_request(
                        "getChat",
                        Map::from_iter([("chat_id".to_owned(), chat_id_string(chat_id))]),
                        Pending::GetChat,
                    );
                }
            }
            Some(Pending::LoadChats) => {
                // `loadChats` лишь наполняет локальную базу; сами чаты
                // забирает параллельный getChats.
            }
            Some(Pending::SetTdlibParameters) => {
                // Успешная инициализация: дальше TDLib сам пришлёт
                // updateAuthorizationState.
            }
            Some(Pending::GetChatHistory {
                chat_id,
                topic_id,
                mark_read,
            }) => {
                let messages: Vec<&Value> = value
                    .get("messages")
                    .and_then(Value::as_array)
                    .map(|items| items.iter().collect())
                    .unwrap_or_default();
                for message in &messages {
                    self.apply_message(message, None);
                }
                // Пустая страница означает, что история закончилась. TDLib
                // может вернуть меньше `limit`, поэтому ориентируемся только
                // на пустой ответ.
                if let Ok(mut state) = self.state.lock() {
                    let history = state.history.entry((chat_id, topic_id)).or_default();
                    history.loading = false;
                    if messages.is_empty() {
                        history.exhausted = true;
                    }
                }
                // Уведомляем всегда: Swift должен снять индикатор загрузки
                // и обновить признак «есть ли ещё история».
                self.observer.on_messages_changed(chat_id);
                if mark_read {
                    self.mark_chat_read(chat_id, topic_id);
                }
            }
            Some(Pending::GetForumTopics { chat_id }) => {
                let topics: Vec<&Value> = value
                    .get("topics")
                    .and_then(Value::as_array)
                    .map(|items| items.iter().collect())
                    .unwrap_or_default();
                let parsed: Vec<TopicInfo> =
                    topics.iter().map(|topic| j::parse_topic(topic)).collect();
                let next_date = j::get_i64(&value, "next_offset_date").unwrap_or(0) as i32;
                let next_message = j::get_i64(&value, "next_offset_message_id").unwrap_or(0);
                let next_topic =
                    j::get_i64(&value, "next_offset_forum_topic_id").unwrap_or(0) as i32;
                let exhausted =
                    parsed.len() < 100 && next_date == 0 && next_message == 0 && next_topic == 0;
                if let Ok(mut state) = self.state.lock() {
                    let cached = state.topics.entry(chat_id).or_default();
                    for topic in parsed {
                        match cached.iter_mut().find(|saved| saved.id == topic.id) {
                            Some(saved) => *saved = topic,
                            None => cached.push(topic),
                        }
                    }
                    cached.sort_by(|a, b| {
                        b.is_pinned
                            .cmp(&a.is_pinned)
                            .then(b.order.cmp(&a.order))
                            .then(b.id.cmp(&a.id))
                    });
                    let state = state.topics_state.entry(chat_id).or_default();
                    state.loading = false;
                    state.exhausted = exhausted;
                    state.offset_date = next_date;
                    state.offset_message_id = next_message;
                    state.offset_topic_id = next_topic;
                }
                self.observer.on_topics_changed(chat_id);
            }
            Some(Pending::GetMe) => {
                if j::type_of(&value) == "user" {
                    let user = j::parse_user(&value);
                    let user_id = user.id;
                    let avatar_to_download = if user.photo_file_id > 0 && user.photo_path.is_none()
                    {
                        Some(user.photo_file_id)
                    } else {
                        None
                    };
                    {
                        let mut state = self.state.lock().unwrap();
                        state.users.insert(user.id, user.clone());
                        state.me = Some(user);
                    }
                    if let Some(file_id) = avatar_to_download {
                        self.download_file(file_id);
                    }
                    // Подтянем bio/полную информацию профиля.
                    self.send_request(
                        "getUserFullInfo",
                        Map::from_iter([("user_id".to_owned(), json!(user_id))]),
                        Pending::GetMeFull { user_id },
                    );
                    self.observer.on_chats_changed();
                }
            }
            Some(Pending::GetMeFull { user_id }) => {
                if j::type_of(&value) == "userFullInfo" {
                    let bio = j::get_str(&value, "bio").unwrap_or("").to_owned();
                    let mut changed = false;
                    {
                        let mut state = self.state.lock().unwrap();
                        if let Some(me) = state.me.as_mut()
                            && me.id == user_id
                            && me.bio != bio
                        {
                            me.bio = bio;
                            changed = true;
                        }
                    }
                    if changed {
                        self.observer.on_chats_changed();
                    }
                }
            }
            Some(Pending::RefreshMe) => {
                // После изменения профиля подтягиваем актуальные данные.
                self.refresh_me();
            }
            Some(Pending::SearchMessages { chat_id }) => {
                let messages: Vec<Value> = value
                    .get("messages")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let mut parsed = Vec::new();
                {
                    let mut state = self.state.lock().unwrap();
                    for message in &messages {
                        let item = {
                            let users = &state.users;
                            let chats = &state.chats;
                            j::parse_message(message, users, chats)
                        };
                        parsed.push(item.clone());
                        let key = (item.chat_id, item.topic_id);
                        let cache = state.messages.entry(key).or_default();
                        if !cache.iter().any(|saved| saved.id == item.id) {
                            cache.push(item);
                            sort_messages(cache);
                        }
                    }
                    state.search_results = parsed;
                }
                self.observer.on_messages_changed(chat_id);
            }
            Some(Pending::GetPinnedMessage { chat_id }) => {
                if j::type_of(&value) == "message" {
                    let item = {
                        let mut state = self.state.lock().unwrap();
                        let parsed = {
                            let users = &state.users;
                            let chats = &state.chats;
                            j::parse_message(&value, users, chats)
                        };
                        state.pinned_messages.insert(chat_id, parsed.clone());
                        let key = (parsed.chat_id, parsed.topic_id);
                        let cache = state.messages.entry(key).or_default();
                        if !cache.iter().any(|saved| saved.id == parsed.id) {
                            cache.push(parsed.clone());
                            sort_messages(cache);
                        }
                        parsed
                    };
                    self.observer.on_messages_changed(item.chat_id);
                }
            }
            Some(Pending::GetContacts) => {
                let users: Vec<UserInfo> = value
                    .get("users")
                    .and_then(Value::as_array)
                    .map(|items| items.iter().map(j::parse_user).collect())
                    .unwrap_or_default();
                let mut state = self.state.lock().unwrap();
                for user in &users {
                    state.users.insert(user.id, user.clone());
                }
                state.contacts = users;
                drop(state);
                self.observer.on_chats_changed();
            }
            Some(Pending::GetMessage { chat_id }) => {
                if j::type_of(&value) == "message" {
                    if let Some(item_chat_id) = self.apply_message(&value, None) {
                        self.observer.on_messages_changed(item_chat_id);
                    } else {
                        self.observer.on_messages_changed(chat_id);
                    }
                }
            }
            Some(Pending::GetAvailableGifts) => {
                if j::type_of(&value) == "availableGifts" {
                    let gifts = j::parse_available_gifts(&value);
                    if let Ok(mut state) = self.state.lock() {
                        state.gifts = gifts;
                    }
                    self.observer.on_chats_changed();
                }
            }
            Some(Pending::GetReceivedGifts) => {
                if j::type_of(&value) == "receivedGifts" {
                    let gifts = j::parse_received_gifts(&value);
                    if let Ok(mut state) = self.state.lock() {
                        state.received_gifts = gifts;
                    }
                    self.observer.on_chats_changed();
                }
            }
            Some(Pending::SendMessage { local_id }) => {
                // TDLib принял сообщение и вернул его временную версию.
                // Убираем локальный «призрак», чтобы не было дубля.
                self.remove_message(local_id);
                if j::type_of(&value) == "message"
                    && let Some(chat_id) = self.apply_message(&value, None)
                {
                    self.observer.on_messages_changed(chat_id);
                }
            }
            Some(Pending::GetUser { user_id }) => {
                // Ответ getUser: кешируем пользователя и обновляем присутствие
                // его личного чата (чат мог появиться раньше самого пользователя).
                if j::type_of(&value) == "user" {
                    let user = j::parse_user(&value);
                    let chats_changed = {
                        let mut state = self.state.lock().unwrap();
                        state.users.insert(user_id, user.clone());
                        let mut changed = false;
                        for chat in state.chats.values_mut() {
                            if chat.user_id == user_id && chat.presence != user.status {
                                chat.presence = user.status.clone();
                                changed = true;
                            }
                        }
                        changed
                    };
                    if user.photo_file_id > 0 && user.photo_path.is_none() {
                        self.download_file(user.photo_file_id);
                    }
                    if chats_changed {
                        self.observer.on_chats_changed();
                    }
                }
            }
            Some(Pending::Ignore) | None => {}
        }
    }

    fn handle_error(&self, value: &Value, pending: Option<Pending>) {
        let message = j::get_str(value, "message").unwrap_or("Неизвестная ошибка TDLib");
        let code = j::get_i64(value, "code").unwrap_or(0);

        match pending {
            Some(Pending::SendMessage { local_id }) => {
                // Убираем только то сообщение, которое не смогло отправиться.
                if let Some((chat_id, _topic_id)) = self.remove_message(local_id) {
                    self.observer.on_messages_changed(chat_id);
                }
                self.observer
                    .on_error(format!("Не удалось отправить сообщение: {message}"));
                return;
            }
            Some(Pending::GetChats) | Some(Pending::LoadChats) => {
                self.chats_loading.store(false, Ordering::Release);
                // 404 от loadChats/getChats означает «чатов больше нет».
                if code == 404 {
                    return;
                }
            }
            Some(Pending::GetChat) if code == 404 => return,
            Some(Pending::GetPinnedMessage { chat_id }) if code == 404 => {
                if let Ok(mut state) = self.state.lock() {
                    state.pinned_messages.remove(&chat_id);
                }
                return;
            }
            Some(Pending::GetMessage { .. }) if code == 404 => return,
            Some(Pending::GetMeFull { .. }) if code == 404 => return,
            Some(Pending::SearchMessages { chat_id }) => {
                if let Ok(mut state) = self.state.lock() {
                    state.search_results.clear();
                }
                self.observer.on_messages_changed(chat_id);
                if code == 404 {
                    return;
                }
            }
            Some(Pending::GetForumTopics { chat_id }) => {
                if let Ok(mut state) = self.state.lock()
                    && let Some(s) = state.topics_state.get_mut(&chat_id)
                {
                    s.loading = false;
                }
                if code == 404 {
                    return;
                }
            }
            Some(Pending::GetChatHistory {
                chat_id, topic_id, ..
            }) => {
                if let Ok(mut state) = self.state.lock()
                    && let Some(history) = state.history.get_mut(&(chat_id, topic_id))
                {
                    history.loading = false;
                }
                // 404/400 по истории не должен пугать пользователя алертом.
                if code == 404 || code == 400 {
                    self.observer.on_messages_changed(chat_id);
                    return;
                }
            }
            Some(Pending::SetTdlibParameters) => {
                // Не повторяем автоматически: каждый повтор инициализации
                // может создать новую авторизационную сессию. Пользователь
                // повторит вручную кнопкой «Повторить».
                self.observer.on_error(format!(
                    "Не удалось инициализировать TDLib: {message}. \
                     Нажмите «Повторить»."
                ));
                return;
            }
            Some(Pending::GetUser { .. }) => {
                // Фоновая догрузка присутствия: тихая неудача, без алерта.
                return;
            }
            _ => {}
        }

        self.observer.on_error(format!("TDLib ({code}): {message}"));
    }

    fn handle_update(&self, kind: &str, value: &Value) {
        match kind {
            "updateAuthorizationState" => {
                if let Some(state) = value.get("authorization_state") {
                    self.handle_auth_state(state);
                }
            }
            "updateMessageEdited" | "updateMessageInteractionInfo" | "updateMessageReaction" => {
                if let (Some(chat_id), Some(message_id)) = (
                    j::get_i64(value, "chat_id"),
                    j::get_i64(value, "message_id"),
                ) {
                    // Полное сообщение содержит актуальные реакции и текст.
                    self.send_request(
                        "getMessage",
                        Map::from_iter([
                            ("chat_id".to_owned(), chat_id_string(chat_id)),
                            ("message_id".to_owned(), json!(message_id)),
                        ]),
                        Pending::GetMessage { chat_id },
                    );
                }
            }
            "updateNewMessage" | "updateMessageSendSucceeded" | "updateMessageContent" => {
                if let Some(message) = value.get("message") {
                    // `updateMessageSendSucceeded` приходит после ответа на sendMessage
                    // и заменяет локальный message_id на настоящий.
                    let old_id = if kind == "updateMessageSendSucceeded" {
                        j::get_i64(value, "old_message_id")
                    } else {
                        None
                    };
                    let preview = message.get("content").and_then(j::message_preview);
                    if let Some(chat_id) = self.apply_message(message, old_id) {
                        if matches!(kind, "updateNewMessage" | "updateMessageSendSucceeded")
                            && let Some(preview) = preview
                        {
                            self.mutate_chat(chat_id, |chat| {
                                if chat.last_message.as_deref() == Some(preview.as_str()) {
                                    false
                                } else {
                                    chat.last_message = Some(preview);
                                    true
                                }
                            });
                            self.observer.on_chats_changed();
                        }
                        self.observer.on_messages_changed(chat_id);
                    }
                }
            }
            "updateNewChat" => {
                if let Some(chat) = value.get("chat").filter(|chat| j::type_of(chat) == "chat")
                    && self.apply_chat(chat)
                {
                    self.observer.on_chats_changed();
                }
            }
            "updateChatTitle" => {
                if let (Some(chat_id), Some(title)) =
                    (j::get_i64(value, "chat_id"), j::get_str(value, "title"))
                    && self.mutate_chat(chat_id, |chat| {
                        if chat.title == title {
                            false
                        } else {
                            chat.title = title.to_owned();
                            true
                        }
                    })
                {
                    self.observer.on_chats_changed();
                }
            }
            "updateChatViewAsTopics" => {
                if let Some(chat_id) = j::get_i64(value, "chat_id") {
                    let is_forum = j::get_bool(value, "view_as_topics");
                    if self.mutate_chat(chat_id, |chat| {
                        if chat.is_forum == is_forum {
                            false
                        } else {
                            chat.is_forum = is_forum;
                            true
                        }
                    }) {
                        self.observer.on_chats_changed();
                    }
                }
            }
            "updateForumTopicInfo" => {
                if let Some(info) = value.get("info") {
                    let chat_id = j::get_i64(info, "chat_id").unwrap_or(0);
                    let topic_id = j::get_i64(info, "forum_topic_id").unwrap_or(0) as i32;
                    if chat_id != 0 && topic_id != 0 {
                        let changed = {
                            let mut state = self.state.lock().unwrap();
                            let topics = state.topics.entry(chat_id).or_default();
                            if let Some(topic) =
                                topics.iter_mut().find(|topic| topic.id == topic_id)
                            {
                                let name = j::get_str(info, "name")
                                    .filter(|name| !name.is_empty())
                                    .unwrap_or("General")
                                    .to_owned();
                                topic.name = name;
                                topic.is_general = j::get_bool(info, "is_general");
                                topic.is_closed = j::get_bool(info, "is_closed");
                                true
                            } else {
                                false
                            }
                        };
                        if changed {
                            self.observer.on_topics_changed(chat_id);
                        }
                    }
                }
            }
            "updateForumTopic" => {
                if let (Some(chat_id), Some(topic_id)) = (
                    j::get_i64(value, "chat_id"),
                    j::get_i64(value, "forum_topic_id").map(|id| id as i32),
                ) {
                    let changed = {
                        let mut state = self.state.lock().unwrap();
                        let topics = state.topics.entry(chat_id).or_default();
                        if let Some(topic) = topics.iter_mut().find(|topic| topic.id == topic_id) {
                            topic.is_pinned = j::get_bool(value, "is_pinned");
                            true
                        } else {
                            false
                        }
                    };
                    if changed {
                        self.observer.on_topics_changed(chat_id);
                    }
                }
            }
            "updateChatPhoto" => {
                if let Some(chat_id) = j::get_i64(value, "chat_id") {
                    let photo = value.get("photo");
                    let photo_path = photo.and_then(j::parse_photo_path);
                    let photo_file_id = photo.map(j::chat_photo_file_id).unwrap_or(0);
                    let changed = self.mutate_chat(chat_id, |chat| {
                        let mut changed = false;
                        if chat.photo_path != photo_path {
                            chat.photo_path = photo_path;
                            changed = true;
                        }
                        if chat.photo_file_id != photo_file_id {
                            chat.photo_file_id = photo_file_id;
                            changed = true;
                        }
                        changed
                    });
                    if photo_file_id != 0 && photo.and_then(j::parse_photo_path).is_none() {
                        self.download_file(photo_file_id);
                    }
                    if changed {
                        self.observer.on_chats_changed();
                    }
                }
            }
            "updateChatReadOutbox" => {
                if let (Some(chat_id), Some(last_read)) = (
                    j::get_i64(value, "chat_id"),
                    j::get_i64(value, "last_read_outbox_message_id"),
                ) && self.mutate_chat(chat_id, |chat| {
                    if chat.last_read_outbox_message_id == last_read {
                        false
                    } else {
                        chat.last_read_outbox_message_id = last_read;
                        true
                    }
                }) {
                    self.observer.on_chats_changed();
                }
            }
            "updateChatLastMessage" => {
                if let Some(chat_id) = j::get_i64(value, "chat_id") {
                    let preview = value
                        .get("last_message")
                        .filter(|message| j::type_of(message) == "message")
                        .and_then(|message| message.get("content"))
                        .and_then(j::message_preview);
                    let order = value.get("positions").and_then(j::main_order);
                    let changed = self.mutate_chat(chat_id, |chat| {
                        let mut changed = false;
                        if chat.last_message != preview {
                            chat.last_message = preview;
                            changed = true;
                        }
                        if let Some(order) = order
                            && chat.order != order
                        {
                            chat.order = order;
                            changed = true;
                        }
                        changed
                    });
                    if changed {
                        self.observer.on_chats_changed();
                    }
                }
            }
            "updateChatPosition" => {
                if let (Some(chat_id), Some(position)) = (
                    j::get_i64(value, "chat_id"),
                    value
                        .get("position")
                        .filter(|p| j::type_of(p) == "chatPosition"),
                ) && position.get("list").map(j::type_of) == Some("chatListMain")
                    && self.mutate_chat(chat_id, |chat| {
                        let mut changed = false;
                        if let Some(order) = j::get_i64(position, "order")
                            && chat.order != order
                        {
                            chat.order = order;
                            changed = true;
                        }
                        let pinned = j::get_bool(position, "is_pinned");
                        if chat.is_pinned != pinned {
                            chat.is_pinned = pinned;
                            changed = true;
                        }
                        changed
                    })
                {
                    self.observer.on_chats_changed();
                }
            }
            "updateChatReadInbox" => {
                if let (Some(chat_id), Some(count)) = (
                    j::get_i64(value, "chat_id"),
                    j::get_i64(value, "unread_count"),
                ) {
                    let unread = count.max(0) as u32;
                    if self.mutate_chat(chat_id, |chat| {
                        if chat.unread_count == unread {
                            false
                        } else {
                            chat.unread_count = unread;
                            true
                        }
                    }) {
                        self.observer.on_chats_changed();
                    }
                }
            }
            "updateMessageSendFailed" => {
                if let Some(old_id) = j::get_i64(value, "old_message_id")
                    && let Some((chat_id, _topic_id)) = self.remove_message(old_id)
                {
                    self.observer.on_messages_changed(chat_id);
                }
            }
            "updateDeleteMessages" => {
                let chat_id = j::get_i64(value, "chat_id");
                let ids: Vec<i64> = value
                    .get("message_ids")
                    .and_then(Value::as_array)
                    .map(|items| items.iter().filter_map(j::value_i64).collect())
                    .unwrap_or_default();
                if let (Some(chat_id), Ok(mut state)) = (chat_id, self.state.lock()) {
                    for ((cached_chat_id, _topic_id), messages) in state.messages.iter_mut() {
                        if *cached_chat_id == chat_id {
                            messages.retain(|message| !ids.contains(&message.id));
                        }
                    }
                }
                if let Some(chat_id) = chat_id {
                    self.observer.on_messages_changed(chat_id);
                }
            }
            "updateFile" => {
                if let Some(file) = value.get("file") {
                    let file_id = j::get_i64(file, "id").unwrap_or(0) as i32;
                    if file_id > 0
                        && let Some(path) = j::parse_file_path(file)
                    {
                        let mut changed = Vec::new();
                        let mut profile_changed = false;
                        let mut chats_changed = false;
                        {
                            let mut state = self.state.lock().unwrap();
                            for messages in state.messages.values_mut() {
                                for message in messages.iter_mut() {
                                    if message.media_file_id == file_id
                                        && message.media_path.as_deref() != Some(path.as_str())
                                    {
                                        message.media_path = Some(path.clone());
                                        changed.push(message.chat_id);
                                    }
                                }
                            }
                            if let Some(me) = state.me.as_mut()
                                && me.photo_file_id == file_id
                                && me.photo_path.as_deref() != Some(path.as_str())
                            {
                                me.photo_path = Some(path.clone());
                                profile_changed = true;
                            }
                            for chat in state.chats.values_mut() {
                                if chat.photo_file_id == file_id
                                    && chat.photo_path.as_deref() != Some(path.as_str())
                                {
                                    chat.photo_path = Some(path.clone());
                                    chats_changed = true;
                                }
                            }
                        }
                        changed.sort_unstable();
                        changed.dedup();
                        for chat_id in changed {
                            self.observer.on_messages_changed(chat_id);
                        }
                        if profile_changed || chats_changed {
                            self.observer.on_chats_changed();
                        }
                    }
                }
            }
            "updateUser" => {
                if let Some(user) = value.get("user") {
                    let user = j::parse_user(user);
                    let avatar_to_download = if user.photo_file_id > 0 && user.photo_path.is_none()
                    {
                        Some(user.photo_file_id)
                    } else {
                        None
                    };
                    let profile_changed = {
                        let mut state = self.state.lock().unwrap();
                        let profile_changed = state.me.as_ref().is_some_and(|me| me.id == user.id);
                        if profile_changed {
                            state.me = Some(user.clone());
                        }
                        state.users.insert(user.id, user);
                        profile_changed
                    };
                    if let Some(file_id) = avatar_to_download {
                        self.download_file(file_id);
                    }
                    if profile_changed {
                        self.observer.on_chats_changed();
                    }
                }
            }
            "updateUserStatus" => {
                // Реальное присутствие собеседника: обновляем кеш
                // пользователей и подзаголовок его личного чата.
                if let Some(user_id) = j::get_i64(value, "user_id") {
                    let token = value
                        .get("status")
                        .map(j::presence_token)
                        .unwrap_or_default();
                    let chats_changed = {
                        let mut state = self.state.lock().unwrap();
                        if let Some(user) = state.users.get_mut(&user_id) {
                            user.status = token.clone();
                        }
                        let mut changed = false;
                        for chat in state.chats.values_mut() {
                            if chat.user_id == user_id && chat.presence != token {
                                chat.presence = token.clone();
                                changed = true;
                            }
                        }
                        changed
                    };
                    if chats_changed {
                        self.observer.on_chats_changed();
                    }
                }
            }
            _ => {
                // Большинство updateChat* несут полный объект chat.
                if let Some(chat) = value.get("chat").filter(|chat| j::type_of(chat) == "chat")
                    && self.apply_chat(chat)
                {
                    self.observer.on_chats_changed();
                }
            }
        }
    }

    fn handle_auth_state(&self, state: &Value) {
        let name = j::type_of(state);
        let auth = j::auth_state(name);
        let hint = j::auth_hint(state);

        let should_react = {
            let mut cache = self.state.lock().unwrap();
            // Одно и то же состояние может прийти дважды (ответ на
            // getAuthorizationState + update). Реагируем только один раз.
            let fresh = cache.last_handled_auth != Some(auth);
            cache.last_handled_auth = Some(auth);
            cache.auth = auth;
            cache.hint = hint.clone();
            if auth == AuthState::Ready
                && let Some(user) = state.get("user")
            {
                cache.me = Some(j::parse_user(user));
            }
            fresh
        };

        if !should_react {
            return;
        }

        self.observer.on_authorization_state(auth, hint);

        match auth {
            AuthState::WaitTdlibParameters => {
                let files_directory = std::path::Path::new(&self.config.database_directory)
                    .join("files")
                    .to_string_lossy()
                    .into_owned();
                self.send_request(
                    "setTdlibParameters",
                    Map::from_iter([
                        ("api_id".to_owned(), json!(self.config.api_id)),
                        ("api_hash".to_owned(), json!(self.config.api_hash)),
                        // database_encryption_key обязателен (bytes => base64
                        // в JSON); пустая строка = незащифрованная база.
                        ("database_encryption_key".to_owned(), json!("")),
                        (
                            "database_directory".to_owned(),
                            json!(self.config.database_directory),
                        ),
                        ("files_directory".to_owned(), json!(files_directory)),
                        ("use_file_database".to_owned(), json!(true)),
                        ("use_chat_info_database".to_owned(), json!(true)),
                        ("use_message_database".to_owned(), json!(true)),
                        ("use_secret_chats".to_owned(), json!(false)),
                        (
                            "system_language_code".to_owned(),
                            json!(self.config.system_language_code),
                        ),
                        ("device_model".to_owned(), json!(self.config.device_model)),
                        (
                            "system_version".to_owned(),
                            json!(self.config.system_version),
                        ),
                        (
                            "application_version".to_owned(),
                            json!(self.config.application_version),
                        ),
                    ]),
                    Pending::SetTdlibParameters,
                );
            }
            AuthState::WaitEncryptionKey => {
                self.send_request(
                    "checkDatabaseEncryptionKey",
                    Map::from_iter([("encryption_key".to_owned(), json!(""))]),
                    Pending::Ignore,
                );
            }
            AuthState::Ready => {
                self.send_request("getMe", Map::new(), Pending::GetMe);
                self.load_chats();
            }
            AuthState::LoggingOut | AuthState::Closing => {
                // Промежуточные состояния. Не закрываем TDLib: после выхода
                // он ещё должен перейти в WaitPhoneNumber, а после закрытия
                // пришлёт окончательный Closed.
            }
            AuthState::Closed => self.close(),
            _ => {}
        }
    }

    /// Повторно запрашивает состояние авторизации и заново реагирует на него.
    /// Вызывается только по действию пользователя, чтобы не создавать цикл
    /// повторных входов и не плодить сессии в Telegram.
    pub(crate) fn retry_authorization(&self) {
        if self.closed.load(Ordering::Relaxed) {
            return;
        }
        {
            let mut state = self.state.lock().unwrap();
            state.last_handled_auth = None;
        }
        self.send_request("getAuthorizationState", Map::new(), Pending::Ignore);
    }

    /// Точечно меняет закешированный чат. Возвращает `true`, если что-то
    /// изменилось и UI нужно об этом сообщить.
    fn mutate_chat(&self, chat_id: i64, change: impl FnOnce(&mut ChatInfo) -> bool) -> bool {
        let mut state = self.state.lock().unwrap();
        match state.chats.get_mut(&chat_id) {
            Some(chat) => change(chat),
            None => false,
        }
    }

    fn apply_chat(&self, chat: &Value) -> bool {
        let fresh = j::parse_chat(chat);
        let mut download_file_id: Option<i32> = None;
        let mut user_to_fetch: Option<i64> = None;
        let changed = {
            let mut state = self.state.lock().unwrap();
            let mut fresh = fresh;
            // Присутствие собеседника личного чата — из кеша пользователей.
            if fresh.user_id > 0 {
                match state.users.get(&fresh.user_id) {
                    Some(user) => fresh.presence = user.status.clone(),
                    // Пользователя ещё не кешировали: запросим и заполним позже.
                    None => user_to_fetch = Some(fresh.user_id),
                }
            }
            match state.chats.get_mut(&fresh.id) {
                Some(saved) => {
                    let mut merged = fresh.clone();
                    if merged.order == 0 {
                        merged.order = saved.order;
                    }
                    if merged.last_message.is_none() {
                        merged.last_message = saved.last_message.clone();
                    }
                    if merged.photo_path.is_none() {
                        merged.photo_path = saved.photo_path.clone();
                    }
                    if merged.photo_file_id == 0 && saved.photo_file_id != 0 {
                        merged.photo_file_id = saved.photo_file_id;
                    }
                    if merged.title == "Без названия" {
                        merged.title = saved.title.clone();
                    }
                    if merged.presence.is_empty() {
                        merged.presence = saved.presence.clone();
                    }
                    let needs_download = merged.photo_file_id != 0 && merged.photo_path.is_none();
                    let photo_file_id = merged.photo_file_id;
                    let changed = *saved != merged;
                    *saved = merged;
                    if needs_download {
                        download_file_id = Some(photo_file_id);
                    }
                    changed
                }
                None => {
                    if fresh.photo_file_id != 0 && fresh.photo_path.is_none() {
                        download_file_id = Some(fresh.photo_file_id);
                    }
                    state.chats.insert(fresh.id, fresh);
                    true
                }
            }
        };
        if let Some(file_id) = download_file_id {
            self.download_file(file_id);
        }
        if let Some(user_id) = user_to_fetch {
            self.send_request(
                "getUser",
                Map::from_iter([("user_id".to_owned(), chat_id_string(user_id))]),
                Pending::GetUser { user_id },
            );
        }
        changed
    }

    fn apply_message(&self, message: &Value, old_id: Option<i64>) -> Option<i64> {
        let (chat_id, download_file_id) = {
            let mut state = self.state.lock().unwrap();
            let parsed = {
                let users = &state.users;
                let chats = &state.chats;
                j::parse_message(message, users, chats)
            };
            let chat_id = parsed.chat_id;
            let topic_id = parsed.topic_id;
            let file_id = parsed.media_file_id;
            let needs_download = file_id > 0 && parsed.media_path.is_none();
            if let Some(old_id) = old_id {
                for messages in state.messages.values_mut() {
                    messages.retain(|item| item.id != old_id);
                }
            }
            let messages = state.messages.entry((chat_id, topic_id)).or_default();
            messages.retain(|item| item.id != parsed.id);
            messages.push(parsed);
            // TDLib отдаёт историю в обратном порядке; в UI нам нужен хронологический.
            // Локальные (отрицательные) id остаются в конце.
            sort_messages(messages);
            (chat_id, needs_download.then_some(file_id))
        };

        if let Some(file_id) = download_file_id {
            self.download_file(file_id);
        }
        Some(chat_id)
    }

    fn download_file(&self, file_id: i32) {
        self.send_request(
            "downloadFile",
            Map::from_iter([
                ("file_id".to_owned(), json!(file_id)),
                ("priority".to_owned(), json!(1)),
                ("offset".to_owned(), json!(0)),
                ("limit".to_owned(), json!(0)),
                ("synchronous".to_owned(), json!(false)),
            ]),
            Pending::Ignore,
        );
    }

    fn remove_message(&self, id: i64) -> Option<ConversationId> {
        let mut state = self.state.lock().ok()?;
        for (conversation, messages) in state.messages.iter_mut() {
            if let Some(position) = messages.iter().position(|item| item.id == id) {
                messages.remove(position);
                return Some(*conversation);
            }
        }
        None
    }

    fn is_ready(&self) -> bool {
        self.state
            .lock()
            .map(|state| state.auth == AuthState::Ready)
            .unwrap_or(false)
    }

    pub(crate) fn authorization_state(&self) -> AuthState {
        self.state
            .lock()
            .map(|state| state.auth)
            .unwrap_or(AuthState::Other)
    }

    pub(crate) fn authorization_hint(&self) -> String {
        self.state
            .lock()
            .map(|state| state.hint.clone())
            .unwrap_or_default()
    }

    pub(crate) fn chats(&self) -> Vec<ChatInfo> {
        let mut chats: Vec<ChatInfo> = self
            .state
            .lock()
            .map(|state| state.chats.values().cloned().collect())
            .unwrap_or_default();
        chats.sort_by_key(|chat| Reverse((chat.order, chat.id)));
        chats
    }

    pub(crate) fn messages(&self, chat_id: i64, topic_id: i32, limit: usize) -> Vec<MessageInfo> {
        let state = self.state.lock().unwrap();
        let all = state
            .messages
            .get(&(chat_id, topic_id))
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        all[all.len().saturating_sub(limit)..].to_vec()
    }

    pub(crate) fn has_more_history(&self, chat_id: i64, topic_id: i32) -> bool {
        self.state
            .lock()
            .map(|state| {
                !state
                    .history
                    .get(&(chat_id, topic_id))
                    .copied()
                    .unwrap_or_default()
                    .exhausted
            })
            .unwrap_or(false)
    }

    pub(crate) fn topics(&self, chat_id: i64) -> Vec<TopicInfo> {
        self.state
            .lock()
            .map(|state| state.topics.get(&chat_id).cloned().unwrap_or_default())
            .unwrap_or_default()
    }

    pub(crate) fn has_more_topics(&self, chat_id: i64) -> bool {
        self.state
            .lock()
            .map(|state| {
                !state
                    .topics_state
                    .get(&chat_id)
                    .copied()
                    .unwrap_or_default()
                    .exhausted
            })
            .unwrap_or(false)
    }

    pub(crate) fn search_results(&self) -> Vec<MessageInfo> {
        self.state.lock().unwrap().search_results.clone()
    }

    pub(crate) fn search_chat_messages(&self, chat_id: i64, topic_id: i32, query: String) {
        if !self.is_ready() {
            return;
        }
        let query = query.trim().to_owned();
        if query.is_empty() {
            if let Ok(mut state) = self.state.lock() {
                state.search_results.clear();
            }
            self.observer.on_messages_changed(chat_id);
            return;
        }
        self.send_request(
            "searchChatMessages",
            Map::from_iter([
                ("chat_id".to_owned(), chat_id_string(chat_id)),
                ("topic_id".to_owned(), topic_json(topic_id)),
                ("query".to_owned(), json!(query)),
                ("sender_id".to_owned(), Value::Null),
                ("from_message_id".to_owned(), json!(0)),
                ("offset".to_owned(), json!(0)),
                ("limit".to_owned(), json!(50)),
                ("filter".to_owned(), Value::Null),
            ]),
            Pending::SearchMessages { chat_id },
        );
    }

    pub(crate) fn pinned_message(&self, chat_id: i64) -> Option<MessageInfo> {
        self.state
            .lock()
            .unwrap()
            .pinned_messages
            .get(&chat_id)
            .cloned()
    }

    pub(crate) fn request_pinned_message(&self, chat_id: i64) {
        if !self.is_ready() {
            return;
        }
        self.send_request(
            "getChatPinnedMessage",
            Map::from_iter([("chat_id".to_owned(), chat_id_string(chat_id))]),
            Pending::GetPinnedMessage { chat_id },
        );
    }

    pub(crate) fn contacts(&self) -> Vec<UserInfo> {
        self.state.lock().unwrap().contacts.clone()
    }

    pub(crate) fn load_contacts(&self) {
        if !self.is_ready() {
            return;
        }
        self.send_request("getContacts", Map::new(), Pending::GetContacts);
    }

    pub(crate) fn create_private_chat(&self, user_id: i64) {
        if !self.is_ready() || user_id <= 0 {
            return;
        }
        self.send_request(
            "createPrivateChat",
            Map::from_iter([
                ("user_id".to_owned(), json!(user_id)),
                ("force".to_owned(), json!(true)),
            ]),
            Pending::GetChat,
        );
    }

    pub(crate) fn search_public_chat(&self, username: String) {
        if !self.is_ready() {
            return;
        }
        let username = username.trim().trim_start_matches('@').to_owned();
        if username.is_empty() {
            return;
        }
        self.send_request(
            "searchPublicChat",
            Map::from_iter([("username".to_owned(), json!(username))]),
            Pending::GetChat,
        );
    }

    pub(crate) fn gifts(&self) -> Vec<GiftInfo> {
        self.state.lock().unwrap().gifts.clone()
    }

    pub(crate) fn load_available_gifts(&self) {
        if !self.is_ready() {
            return;
        }
        self.send_request("getAvailableGifts", Map::new(), Pending::GetAvailableGifts);
    }

    pub(crate) fn send_gift(&self, gift_id: i64, user_id: i64) {
        if !self.is_ready() || gift_id <= 0 || user_id <= 0 {
            return;
        }
        self.send_request(
            "sendGift",
            Map::from_iter([
                ("gift_id".to_owned(), json!(gift_id)),
                (
                    "owner_id".to_owned(),
                    json!({"@type": "messageSenderUser", "user_id": user_id}),
                ),
                (
                    "text".to_owned(),
                    json!({"@type":"formattedText","text":"","entities":[]}),
                ),
                ("is_private".to_owned(), json!(false)),
                ("pay_for_upgrade".to_owned(), json!(false)),
            ]),
            Pending::Ignore,
        );
    }

    pub(crate) fn received_gifts(&self) -> Vec<ReceivedGiftInfo> {
        self.state.lock().unwrap().received_gifts.clone()
    }

    pub(crate) fn load_received_gifts(&self) {
        if !self.is_ready() {
            return;
        }
        let Some(me_id) = self.state.lock().unwrap().me.as_ref().map(|u| u.id) else {
            return;
        };
        self.send_request(
            "getReceivedGifts",
            Map::from_iter([
                ("business_connection_id".to_owned(), json!("")),
                (
                    "owner_id".to_owned(),
                    json!({"@type": "messageSenderUser", "user_id": me_id}),
                ),
                ("collection_id".to_owned(), json!(0)),
                ("exclude_unsaved".to_owned(), json!(false)),
                ("exclude_saved".to_owned(), json!(false)),
                ("exclude_unlimited".to_owned(), json!(false)),
                ("exclude_upgradable".to_owned(), json!(false)),
                ("exclude_non_upgradable".to_owned(), json!(false)),
                ("exclude_upgraded".to_owned(), json!(false)),
                ("exclude_without_colors".to_owned(), json!(false)),
                ("exclude_hosted".to_owned(), json!(false)),
                ("sort_by_price".to_owned(), json!(false)),
                ("offset".to_owned(), json!("")),
                ("limit".to_owned(), json!(100)),
            ]),
            Pending::GetReceivedGifts,
        );
    }

    pub(crate) fn me(&self) -> Option<UserInfo> {
        self.state.lock().unwrap().me.clone()
    }

    /// Повторно запрашивает свой профиль (например, при открытии экрана профиля).
    pub(crate) fn refresh_me(&self) {
        if !self.is_ready() {
            return;
        }
        self.send_request("getMe", Map::new(), Pending::GetMe);
    }

    pub(crate) fn set_name(&self, first_name: String, last_name: String) {
        if !self.is_ready() {
            return;
        }
        self.send_request(
            "setName",
            Map::from_iter([
                ("first_name".to_owned(), json!(first_name)),
                ("last_name".to_owned(), json!(last_name)),
            ]),
            Pending::RefreshMe,
        );
    }

    pub(crate) fn set_bio(&self, bio: String) {
        if !self.is_ready() {
            return;
        }
        self.send_request(
            "setBio",
            Map::from_iter([("bio".to_owned(), json!(bio))]),
            Pending::RefreshMe,
        );
    }

    pub(crate) fn set_username(&self, username: String) {
        if !self.is_ready() {
            return;
        }
        self.send_request(
            "setUsername",
            Map::from_iter([("username".to_owned(), json!(username))]),
            Pending::RefreshMe,
        );
    }

    pub(crate) fn set_profile_photo(&self, path: String) {
        if !self.is_ready() {
            return;
        }
        if !std::path::Path::new(&path).is_file() {
            self.observer
                .on_error("Файл фото не найден для обновления профиля.".to_owned());
            return;
        }
        self.send_request(
            "setProfilePhoto",
            Map::from_iter([
                (
                    "photo".to_owned(),
                    json!({
                        "@type": "inputChatPhotoStatic",
                        "photo": {"@type": "inputFileLocal", "path": path}
                    }),
                ),
                ("is_public".to_owned(), json!(true)),
            ]),
            Pending::RefreshMe,
        );
    }

    pub(crate) fn delete_profile_photo(&self, file_id: i32) {
        if !self.is_ready() {
            return;
        }
        if file_id <= 0 {
            return;
        }
        self.send_request(
            "deleteProfilePhoto",
            Map::from_iter([("profile_photo_id".to_owned(), json!(file_id))]),
            Pending::RefreshMe,
        );
    }

    pub(crate) fn toggle_reaction(&self, chat_id: i64, message_id: i64, emoji: String) {
        if !self.is_ready() || message_id <= 0 || emoji.is_empty() {
            return;
        }
        let chosen = self
            .state
            .lock()
            .ok()
            .map(|state| {
                state
                    .messages
                    .values()
                    .flatten()
                    .find(|message| {
                        message.chat_id == chat_id
                            && message.id == message_id
                            && message
                                .reactions
                                .iter()
                                .any(|reaction| reaction.emoji == emoji && reaction.is_chosen)
                    })
                    .is_some()
            })
            .unwrap_or(false);
        let method = if chosen {
            "removeMessageReaction"
        } else {
            "addMessageReaction"
        };
        let mut params = Map::from_iter([
            ("chat_id".to_owned(), chat_id_string(chat_id)),
            ("message_id".to_owned(), json!(message_id)),
            (
                "reaction_type".to_owned(),
                json!({"@type": "reactionTypeEmoji", "emoji": emoji}),
            ),
        ]);
        if !chosen {
            params.insert("is_big".to_owned(), json!(false));
            params.insert("update_recent_reactions".to_owned(), json!(true));
        }
        self.send_request(method, params, Pending::Ignore);
    }

    pub(crate) fn send_voice(&self, chat_id: i64, topic_id: i32, path: String, duration: i64) {
        if !self.is_ready() {
            return;
        }
        if !std::path::Path::new(&path).is_file() {
            self.observer
                .on_error("Файл голосового сообщения не найден.".to_owned());
            return;
        }
        let local_id = self.push_local_message(
            chat_id,
            topic_id,
            "🎤 Голосовое сообщение".to_owned(),
            MessageKind::Voice,
            Some(path.clone()),
            0,
        );
        self.send_request(
            "sendMessage",
            Map::from_iter([
                ("chat_id".to_owned(), chat_id_string(chat_id)),
                ("topic_id".to_owned(), topic_json(topic_id)),
                ("reply_to".to_owned(), Value::Null),
                ("options".to_owned(), Value::Null),
                ("reply_markup".to_owned(), Value::Null),
                (
                    "input_message_content".to_owned(),
                    json!({
                        "@type": "inputMessageVoiceNote",
                        "voice_note": {
                            "@type": "inputVoiceNote",
                            "voice_note": {"@type": "inputFileLocal", "path": path},
                            "duration": duration,
                            "waveform": ""
                        },
                        "caption": {"@type": "formattedText", "text": "", "entities": []},
                        "self_destruct_type": null
                    }),
                ),
            ]),
            Pending::SendMessage { local_id },
        );
    }

    pub(crate) fn load_chats(&self) {
        if !self.is_ready() {
            return;
        }
        // Не запускаем второй запрос, пока не пришёл ответ на первый.
        if self.chats_loading.swap(true, Ordering::AcqRel) {
            return;
        }

        // Схема TDLib 1.8+: getChats возвращает чаты С НАЧАЛА списка
        // (offset_order/offset_chat_id из схемы удалены), поэтому страница
        // запрашивается как «сколько уже в кеше + размер страницы».
        // loadChats параллельно догружает новые чаты в локальную базу.
        let limit = {
            let state = self.state.lock().unwrap();
            (state.chats.len() as i64 + CHATS_PAGE_SIZE).min(i32::MAX as i64)
        };

        self.send_request(
            "getChats",
            Map::from_iter([
                ("chat_list".to_owned(), j::chat_list_main()),
                ("limit".to_owned(), json!(limit)),
            ]),
            Pending::GetChats,
        );
        self.send_request(
            "loadChats",
            Map::from_iter([
                ("chat_list".to_owned(), j::chat_list_main()),
                ("limit".to_owned(), json!(CHATS_PAGE_SIZE)),
            ]),
            Pending::LoadChats,
        );
    }

    pub(crate) fn load_archived_chats(&self) {
        if !self.is_ready() {
            return;
        }
        let archive_list = json!({"@type": "chatListArchive"});
        self.send_request(
            "loadChats",
            Map::from_iter([
                ("chat_list".to_owned(), archive_list.clone()),
                ("limit".to_owned(), json!(100)),
            ]),
            Pending::Ignore,
        );
        self.send_request(
            "getChats",
            Map::from_iter([
                ("chat_list".to_owned(), archive_list),
                ("limit".to_owned(), json!(ARCHIVE_PAGE_SIZE)),
            ]),
            Pending::Ignore,
        );
    }

    pub(crate) fn open_chat(&self, chat_id: i64, topic_id: i32) {
        if !self.is_ready() {
            return;
        }
        // Сразу гасим бейдж, не дожидаясь updateChatReadInbox.
        if self.mutate_chat(chat_id, |chat| {
            if chat.unread_count == 0 {
                false
            } else {
                chat.unread_count = 0;
                true
            }
        }) {
            self.observer.on_chats_changed();
        }
        if let Ok(mut state) = self.state.lock() {
            let history = state.history.entry((chat_id, topic_id)).or_default();
            history.loading = true;
            history.exhausted = false;
        }
        self.send_history_request(chat_id, topic_id, 0, true);
    }

    pub(crate) fn load_history(&self, chat_id: i64, topic_id: i32, from_message_id: i64) {
        if !self.is_ready() {
            return;
        }
        {
            let mut state = self.state.lock().unwrap();
            let history = state.history.entry((chat_id, topic_id)).or_default();
            // Не дублируем запрос и не листаем дальше конца истории.
            if history.loading || history.exhausted {
                return;
            }
            history.loading = true;
        }
        self.send_history_request(chat_id, topic_id, from_message_id, false);
    }

    fn send_history_request(
        &self,
        chat_id: i64,
        topic_id: i32,
        from_message_id: i64,
        mark_read: bool,
    ) {
        let mut params = Map::from_iter([
            ("chat_id".to_owned(), chat_id_string(chat_id)),
            ("from_message_id".to_owned(), json!(from_message_id)),
            ("offset".to_owned(), json!(0)),
            ("limit".to_owned(), json!(40)),
        ]);
        let method = if topic_id > 0 {
            params.insert("forum_topic_id".to_owned(), json!(topic_id));
            "getForumTopicHistory"
        } else {
            params.insert("only_local".to_owned(), json!(false));
            "getChatHistory"
        };
        self.send_request(
            method,
            params,
            Pending::GetChatHistory {
                chat_id,
                topic_id,
                mark_read,
            },
        );
    }

    /// Загружает список топиков форум-группы (с пагинацией).
    pub(crate) fn load_topics(&self, chat_id: i64) {
        if !self.is_ready() {
            return;
        }
        let offsets = {
            let mut state = self.state.lock().unwrap();
            let topics = state.topics_state.entry(chat_id).or_default();
            if topics.loading || topics.exhausted {
                return;
            }
            topics.loading = true;
            (
                topics.offset_date,
                topics.offset_message_id,
                topics.offset_topic_id,
            )
        };
        self.send_request(
            "getForumTopics",
            Map::from_iter([
                ("chat_id".to_owned(), chat_id_string(chat_id)),
                ("query".to_owned(), json!("")),
                ("icon_custom_emoji_id".to_owned(), json!(0)),
                ("exclude_open".to_owned(), json!(false)),
                ("exclude_closed".to_owned(), json!(false)),
                ("offset_date".to_owned(), json!(offsets.0)),
                ("offset_message_id".to_owned(), json!(offsets.1)),
                ("offset_forum_topic_id".to_owned(), json!(offsets.2)),
                ("limit".to_owned(), json!(100)),
            ]),
            Pending::GetForumTopics { chat_id },
        );
    }

    /// Помечает реальные (не локальные) входящие сообщения переписки прочитанными.
    fn mark_chat_read(&self, chat_id: i64, topic_id: i32) {
        let ids: Vec<Value> = {
            let state = self.state.lock().unwrap();
            state
                .messages
                .get(&(chat_id, topic_id))
                .map(|messages| {
                    messages
                        .iter()
                        .rev()
                        .filter(|message| !message.is_outgoing && message.id > 0)
                        .take(100)
                        .map(|message| chat_id_string(message.id))
                        .collect()
                })
                .unwrap_or_default()
        };
        if ids.is_empty() {
            return;
        }
        self.send_request(
            "viewMessages",
            Map::from_iter([
                ("chat_id".to_owned(), chat_id_string(chat_id)),
                ("message_ids".to_owned(), Value::Array(ids)),
                // source обязателен; для топика своя вариация MessageSource.
                ("source".to_owned(), message_source(topic_id)),
                ("force_read".to_owned(), json!(true)),
            ]),
            Pending::Ignore,
        );
    }

    fn push_local_message(
        &self,
        chat_id: i64,
        topic_id: i32,
        text: String,
        kind: MessageKind,
        media_path: Option<String>,
        reply_to_message_id: i64,
    ) -> i64 {
        let local_id = self.next_local_id.fetch_sub(1, Ordering::Relaxed);
        let sender_name = self
            .me()
            .map(|me| j::full_name(&me))
            .unwrap_or_else(|| "Я".to_owned());
        let local = MessageInfo {
            id: local_id,
            chat_id,
            topic_id,
            sender_name,
            text,
            kind,
            media_path,
            file_name: None,
            duration: 0,
            width: 0,
            height: 0,
            media_file_id: 0,
            date: now(),
            is_outgoing: true,
            is_pending: true,
            is_failed: false,
            reply_to_message_id,
            reply_preview: None,
            is_edited: false,
            reactions: Vec::new(),
        };
        {
            let mut state = self.state.lock().unwrap();
            let messages = state.messages.entry((chat_id, topic_id)).or_default();
            messages.push(local);
            sort_messages(messages);
        }
        self.observer.on_messages_changed(chat_id);
        local_id
    }

    pub(crate) fn send_message(
        &self,
        chat_id: i64,
        topic_id: i32,
        text: String,
        reply_to_message_id: i64,
    ) {
        if !self.is_ready() || text.trim().is_empty() {
            return;
        }
        let local_id = self.push_local_message(
            chat_id,
            topic_id,
            text.clone(),
            MessageKind::Text,
            None,
            reply_to_message_id,
        );

        self.send_request(
            "sendMessage",
            Map::from_iter([
                ("chat_id".to_owned(), chat_id_string(chat_id)),
                ("topic_id".to_owned(), topic_json(topic_id)),
                ("reply_to".to_owned(), reply_to_json(reply_to_message_id)),
                ("options".to_owned(), Value::Null),
                ("reply_markup".to_owned(), Value::Null),
                (
                    "input_message_content".to_owned(),
                    json!({
                        "@type": "inputMessageText",
                        "text": {"@type": "formattedText", "text": text, "entities": []},
                        "disable_web_page_preview": false,
                        "clear_draft": true
                    }),
                ),
            ]),
            Pending::SendMessage { local_id },
        );
    }

    pub(crate) fn send_photo(
        &self,
        chat_id: i64,
        topic_id: i32,
        path: String,
        caption: String,
        reply_to_message_id: i64,
    ) {
        self.send_media(
            chat_id,
            topic_id,
            path,
            caption,
            MessageKind::Photo,
            reply_to_message_id,
        );
    }

    pub(crate) fn send_video(
        &self,
        chat_id: i64,
        topic_id: i32,
        path: String,
        caption: String,
        reply_to_message_id: i64,
    ) {
        self.send_media(
            chat_id,
            topic_id,
            path,
            caption,
            MessageKind::Video,
            reply_to_message_id,
        );
    }

    pub(crate) fn send_document(
        &self,
        chat_id: i64,
        topic_id: i32,
        path: String,
        caption: String,
        reply_to_message_id: i64,
    ) {
        self.send_media(
            chat_id,
            topic_id,
            path,
            caption,
            MessageKind::Document,
            reply_to_message_id,
        );
    }

    fn send_media(
        &self,
        chat_id: i64,
        topic_id: i32,
        path: String,
        caption: String,
        kind: MessageKind,
        reply_to_message_id: i64,
    ) {
        if !self.is_ready() {
            self.observer
                .on_error("Клиент не готов. Подождите подключения.".to_owned());
            return;
        }
        if !std::path::Path::new(&path).is_file() {
            self.observer
                .on_error("Файл не найден или недоступен для отправки.".to_owned());
            return;
        }

        let caption = caption.trim().to_owned();
        let label = match kind {
            MessageKind::Photo => "📷 Фото",
            MessageKind::Video => "🎬 Видео",
            _ => "📄 Документ",
        };
        let text = if caption.is_empty() {
            label.to_owned()
        } else {
            caption.clone()
        };
        let local_id = self.push_local_message(
            chat_id,
            topic_id,
            text,
            kind,
            Some(path.clone()),
            reply_to_message_id,
        );
        let formatted_caption = json!({"@type": "formattedText", "text": caption, "entities": []});
        let content = match kind {
            MessageKind::Photo => json!({
                "@type": "inputMessagePhoto",
                "photo": {"@type": "inputFileLocal", "path": path},
                "caption": formatted_caption,
                "width": 0,
                "height": 0,
                "show_caption_above_media": false,
                "has_spoiler": false
            }),
            MessageKind::Video => json!({
                "@type": "inputMessageVideo",
                "video": {"@type": "inputFileLocal", "path": path},
                "caption": formatted_caption,
                "duration": 0,
                "width": 0,
                "height": 0,
                "supports_streaming": true,
                "show_caption_above_media": false
            }),
            _ => json!({
                "@type": "inputMessageDocument",
                "document": {"@type": "inputFileLocal", "path": path},
                "caption": formatted_caption,
                "disable_content_type_detection": false
            }),
        };
        self.send_request(
            "sendMessage",
            Map::from_iter([
                ("chat_id".to_owned(), chat_id_string(chat_id)),
                ("topic_id".to_owned(), topic_json(topic_id)),
                ("reply_to".to_owned(), reply_to_json(reply_to_message_id)),
                ("options".to_owned(), Value::Null),
                ("reply_markup".to_owned(), Value::Null),
                ("input_message_content".to_owned(), content),
            ]),
            Pending::SendMessage { local_id },
        );
    }

    pub(crate) fn edit_message_text(&self, chat_id: i64, message_id: i64, text: String) {
        if !self.is_ready() || message_id <= 0 || text.trim().is_empty() {
            return;
        }
        self.send_request(
            "editMessageText",
            Map::from_iter([
                ("chat_id".to_owned(), chat_id_string(chat_id)),
                ("message_id".to_owned(), json!(message_id)),
                ("reply_markup".to_owned(), Value::Null),
                (
                    "input_message_content".to_owned(),
                    json!({
                        "@type": "inputMessageText",
                        "text": {"@type": "formattedText", "text": text, "entities": []},
                        "disable_web_page_preview": false,
                        "clear_draft": false
                    }),
                ),
            ]),
            Pending::Ignore,
        );
    }

    pub(crate) fn delete_messages(&self, chat_id: i64, message_ids: Vec<i64>, revoke: bool) {
        if !self.is_ready() || message_ids.is_empty() {
            return;
        }
        let ids: Vec<Value> = message_ids
            .iter()
            .filter(|id| **id > 0)
            .map(|id| json!(*id))
            .collect();
        if ids.is_empty() {
            return;
        }
        self.send_request(
            "deleteMessages",
            Map::from_iter([
                ("chat_id".to_owned(), chat_id_string(chat_id)),
                ("message_ids".to_owned(), Value::Array(ids)),
                ("revoke".to_owned(), json!(revoke)),
            ]),
            Pending::Ignore,
        );
    }

    pub(crate) fn forward_messages(
        &self,
        to_chat_id: i64,
        to_topic_id: i32,
        from_chat_id: i64,
        message_ids: Vec<i64>,
    ) {
        if !self.is_ready() || message_ids.is_empty() {
            return;
        }
        let ids: Vec<Value> = message_ids
            .iter()
            .filter(|id| **id > 0)
            .map(|id| json!(*id))
            .collect();
        if ids.is_empty() {
            return;
        }
        self.send_request(
            "forwardMessages",
            Map::from_iter([
                ("chat_id".to_owned(), chat_id_string(to_chat_id)),
                ("topic_id".to_owned(), topic_json(to_topic_id)),
                ("from_chat_id".to_owned(), chat_id_string(from_chat_id)),
                ("message_ids".to_owned(), Value::Array(ids)),
                ("options".to_owned(), Value::Null),
                ("send_copy".to_owned(), json!(false)),
                ("remove_caption".to_owned(), json!(false)),
            ]),
            Pending::Ignore,
        );
    }

    pub(crate) fn logout(&self) {
        // logOut завершает только текущую сессию. Другие устройства
        // пользователя остаются в аккаунте; вызывается только по кнопке.
        self.send_request("logOut", Map::new(), Pending::Ignore);
    }

    pub(crate) fn submit_phone(&self, phone: String) {
        let Some(phone) = j::normalize_phone(&phone) else {
            self.observer.on_error(
                "Некорректный номер. Введите номер в международном формате, \
                 например +7 999 123-45-67."
                    .to_owned(),
            );
            return;
        };
        self.send_request(
            "setAuthenticationPhoneNumber",
            Map::from_iter([
                ("phone_number".to_owned(), json!(phone)),
                // settings обязателен; null => настройки по умолчанию
                // (без флеш-колла и SMS-retriever — их на iOS нет).
                ("settings".to_owned(), Value::Null),
            ]),
            Pending::Ignore,
        );
    }

    pub(crate) fn submit_email(&self, email: String) {
        self.send_request(
            "setAuthenticationEmailAddress",
            Map::from_iter([("email_address".to_owned(), json!(email))]),
            Pending::Ignore,
        );
    }

    pub(crate) fn submit_email_code(&self, code: String) {
        self.send_request(
            "checkAuthenticationEmailCode",
            Map::from_iter([(
                "code".to_owned(),
                json!({"@type": "emailAddressAuthenticationCode", "code": code}),
            )]),
            Pending::Ignore,
        );
    }

    pub(crate) fn submit_code(&self, code: String) {
        self.send_request(
            "checkAuthenticationCode",
            Map::from_iter([("code".to_owned(), json!(code))]),
            Pending::Ignore,
        );
    }

    pub(crate) fn submit_password(&self, password: String) {
        self.send_request(
            "checkAuthenticationPassword",
            Map::from_iter([("password".to_owned(), json!(password))]),
            Pending::Ignore,
        );
    }

    pub(crate) fn register_user(&self, first_name: String, last_name: String) {
        self.send_request(
            "registerUser",
            Map::from_iter([
                ("first_name".to_owned(), json!(first_name)),
                ("last_name".to_owned(), json!(last_name)),
                // disable_notification обязателен: уведомим контакты о входе.
                ("disable_notification".to_owned(), json!(false)),
            ]),
            Pending::Ignore,
        );
    }
}

impl Drop for ClientInner {
    fn drop(&mut self) {
        self.close();
        // Страховка на случай, если поток уже завершился: destroy идемпотентен.
        self.transport.close();
    }
}

/// Сначала реальные сообщения по возрастанию id, затем локальные в порядке
/// их создания (сначала -1, затем -2 и т.д.).
fn sort_messages(messages: &mut [MessageInfo]) {
    messages.sort_by_key(|item| {
        if item.id < 0 {
            (true, -item.id)
        } else {
            (false, item.id)
        }
    });
}

fn chat_id_string(id: i64) -> Value {
    // TDLib хранит chat_id как int64 и в JSON ожидает строку.
    Value::String(id.to_string())
}

/// `source` для viewMessages: история чата или история форум-топика.
fn message_source(topic_id: i32) -> Value {
    if topic_id > 0 {
        json!({"@type": "messageSourceForumTopicHistory"})
    } else {
        json!({"@type": "messageSourceChatHistory"})
    }
}

/// `topic_id` для sendMessage: null для обычного чата или форум-топик.
fn topic_json(topic_id: i32) -> Value {
    if topic_id > 0 {
        json!({"@type": "messageTopicForum", "forum_topic_id": topic_id})
    } else {
        Value::Null
    }
}

fn reply_to_json(reply_to_message_id: i64) -> Value {
    if reply_to_message_id > 0 {
        json!({
            "@type": "inputMessageReplyToMessage",
            "message_id": reply_to_message_id,
            "quote": null,
            "checklist_task_id": 0,
            "poll_option_id": ""
        })
    } else {
        Value::Null
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}
