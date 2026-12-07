//! Парсинг JSON-представления TDLib API.
//!
//! TDLib сериализует int64 как строки, а int53 как числа, поэтому все
//! числовые поля читаются через `as_i64_flex`.

use crate::model::{
    AuthState, ChatInfo, GiftInfo, MessageInfo, MessageKind, ReactionInfo, ReceivedGiftInfo,
    TopicInfo, UserInfo,
};
use serde_json::{Value, json};

pub fn type_of(value: &Value) -> &str {
    value.get("@type").and_then(Value::as_str).unwrap_or("")
}

pub fn as_i64_flex(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Number(number) => number
            .as_i64()
            .or_else(|| number.as_f64().map(|n| n as i64)),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

pub fn value_i64(value: &Value) -> Option<i64> {
    as_i64_flex(Some(value))
}

pub fn get_i64(value: &Value, key: &str) -> Option<i64> {
    as_i64_flex(value.get(key))
}

pub fn get_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

pub fn get_bool(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

pub fn auth_state(name: &str) -> AuthState {
    match name {
        "authorizationStateWaitTdlibParameters" => AuthState::WaitTdlibParameters,
        "authorizationStateWaitEncryptionKey" => AuthState::WaitEncryptionKey,
        "authorizationStateWaitPhoneNumber" => AuthState::WaitPhoneNumber,
        "authorizationStateWaitEmailAddress" => AuthState::WaitEmailAddress,
        "authorizationStateWaitEmailCode" => AuthState::WaitEmailCode,
        "authorizationStateWaitCode" => AuthState::WaitCode,
        "authorizationStateWaitRegistration" => AuthState::WaitRegistration,
        "authorizationStateWaitPassword" => AuthState::WaitPassword,
        "authorizationStateWaitPremiumPurchase" => AuthState::WaitPremiumPurchase,
        "authorizationStateReady" => AuthState::Ready,
        "authorizationStateLoggingOut" => AuthState::LoggingOut,
        "authorizationStateClosing" => AuthState::Closing,
        "authorizationStateClosed" => AuthState::Closed,
        _ => AuthState::Other,
    }
}

/// Приводит номер к международному формату `+<цифры>`.
///
/// Понимает пробелы, дефисы, скобки, точки, префикс `00` и российскую
/// запись с `8`. Возвращает `None`, если номер явно некорректный.
pub fn normalize_phone(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut has_plus = false;
    let mut digits = String::new();
    for (index, ch) in trimmed.chars().enumerate() {
        match ch {
            '+' => {
                if index != 0 || has_plus {
                    return None;
                }
                has_plus = true;
            }
            '0'..='9' => digits.push(ch),
            ' ' | '\t' | '\n' | '\r' | '-' | '(' | ')' | '.' | '\u{00A0}' => {}
            _ => return None,
        }
    }

    if digits.is_empty() {
        return None;
    }

    // Префикс международного доступа 00.
    if !has_plus && digits.starts_with("00") {
        digits.drain(..2);
    }

    // Российская запись: 8XXXXXXXXXX -> +7XXXXXXXXXX.
    if !has_plus && digits.len() == 11 && digits.starts_with('8') {
        digits.replace_range(..1, "7");
    }

    // После «+» номер не может начинаться с нуля.
    if digits.starts_with('0') || !(7..=15).contains(&digits.len()) {
        return None;
    }

    Some(format!("+{digits}"))
}

/// Текст, который нужно показать пользователю в текущем состоянии.
pub fn auth_hint(state: &Value) -> String {
    let state = state.get("authorization_state").unwrap_or(state);
    match type_of(state) {
        "authorizationStateWaitEncryptionKey" => {
            "Введите пароль локальной базы (обычно пустой)".into()
        }
        "authorizationStateWaitPhoneNumber" => {
            "Введите номер в международном формате: +<код страны><номер>. \
             Пробелы, дефисы и скобки можно использовать."
                .into()
        }
        "authorizationStateWaitEmailAddress" => "Введите адрес электронной почты".into(),
        "authorizationStateWaitEmailCode" => code_hint(state, "Код из письма"),
        "authorizationStateWaitCode" => code_hint(state, "Код из SMS"),
        "authorizationStateWaitRegistration" => "Введите имя и фамилию".into(),
        "authorizationStateWaitPassword" => password_hint(state),
        "authorizationStateWaitPremiumPurchase" => {
            "Для этого аккаунта требуется Telegram Premium".into()
        }
        "authorizationStateReady" => "".into(),
        "authorizationStateLoggingOut" => "Выходим из аккаунта…".into(),
        "authorizationStateClosing" => "Завершаем работу клиента…".into(),
        "authorizationStateClosed" => {
            "Клиент закрыт. Нажмите «Перезапустить», чтобы подключиться снова.".into()
        }
        _ => "Ожидание ответа Telegram…".into(),
    }
}

fn code_hint(state: &Value, fallback: &str) -> String {
    state
        .get("code_info")
        .and_then(|info| info.get("text"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| fallback.to_owned())
}

fn password_hint(state: &Value) -> String {
    state
        .get("password_hint")
        .and_then(Value::as_str)
        .filter(|hint| !hint.is_empty())
        .map(|hint| format!("Пароль Telegram (подсказка: {hint})"))
        .unwrap_or_else(|| "Введите пароль Telegram".to_owned())
}

pub fn parse_user(value: &Value) -> UserInfo {
    let profile_photo = value.get("profile_photo");
    let username = get_str(value, "username")
        .map(str::to_owned)
        .filter(|name| !name.is_empty())
        .or_else(|| {
            value.get("usernames").and_then(|u| {
                get_str(u, "editable_username")
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .or_else(|| {
                        u.get("active_usernames")
                            .and_then(Value::as_array)
                            .and_then(|arr| arr.first())
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                    })
            })
        })
        .unwrap_or_default();
    UserInfo {
        id: get_i64(value, "id").unwrap_or(0),
        first_name: get_str(value, "first_name").unwrap_or("").to_owned(),
        last_name: get_str(value, "last_name").unwrap_or("").to_owned(),
        username,
        phone_number: get_str(value, "phone_number").unwrap_or("").to_owned(),
        photo_path: profile_photo.and_then(parse_profile_photo_path),
        photo_file_id: profile_photo.map(profile_photo_file_id).unwrap_or(0),
        bio: get_str(value, "bio").unwrap_or("").to_owned(),
        status: value.get("status").map(presence_token).unwrap_or_default(),
    }
}

/// Токен присутствия пользователя (userStatus* из TDLib).
/// "online" | "offline" | "recently" | "lastWeek" | "lastMonth" | "".
pub fn presence_token(status: &Value) -> String {
    match type_of(status) {
        "userStatusOnline" => "online",
        "userStatusOffline" => "offline",
        "userStatusRecently" => "recently",
        "userStatusLastWeek" => "lastWeek",
        "userStatusLastMonth" => "lastMonth",
        _ => "",
    }
    .to_owned()
}

/// Аватар профиля: предпочитаем большое фото, но довольствуемся малым.
pub fn parse_profile_photo_path(photo: &Value) -> Option<String> {
    if photo.is_null() {
        return None;
    }
    photo
        .get("big")
        .and_then(parse_file_path)
        .or_else(|| photo.get("small").and_then(parse_file_path))
}

pub fn profile_photo_file_id(photo: &Value) -> i32 {
    photo
        .get("big")
        .or_else(|| photo.get("small"))
        .and_then(|file| get_i64(file, "id"))
        .map(|id| id as i32)
        .unwrap_or(0)
}

/// ID форум-топика из `message.topic_id`; 0 для обычных сообщений.
pub fn message_topic_id(value: &Value) -> i32 {
    let Some(topic) = value.get("topic_id") else {
        return 0;
    };
    match type_of(topic) {
        "messageTopicForum" => get_i64(topic, "forum_topic_id").unwrap_or(0) as i32,
        _ => 0,
    }
}

/// Описание топика из ответа `getForumTopics`.
pub fn parse_topic(value: &Value) -> TopicInfo {
    let info = value.get("info");
    let id = info
        .and_then(|info| get_i64(info, "forum_topic_id"))
        .unwrap_or(0) as i32;
    let name = info
        .and_then(|info| get_str(info, "name"))
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| "General".to_owned());
    TopicInfo {
        chat_id: info.and_then(|info| get_i64(info, "chat_id")).unwrap_or(0),
        id,
        name,
        last_message: value
            .get("last_message")
            .and_then(|message| message.get("content"))
            .and_then(message_preview),
        unread_count: get_i64(value, "unread_count").unwrap_or(0).max(0) as u32,
        is_pinned: get_bool(value, "is_pinned"),
        is_closed: info
            .map(|info| get_bool(info, "is_closed"))
            .unwrap_or(false),
        is_general: info
            .map(|info| get_bool(info, "is_general"))
            .unwrap_or(false),
        order: get_i64(value, "order").unwrap_or(0),
    }
}

/// Позиция чата в основном списке (не в архиве).
pub fn main_order(positions: &Value) -> Option<i64> {
    positions
        .as_array()?
        .iter()
        .find(|position| position.get("list").map(type_of) == Some("chatListMain"))
        .and_then(|position| get_i64(position, "order"))
}

fn main_is_pinned(positions: &Value) -> Option<bool> {
    positions
        .as_array()?
        .iter()
        .find(|position| position.get("list").map(type_of) == Some("chatListMain"))
        .map(|position| get_bool(position, "is_pinned"))
}

fn is_archived(positions: Option<&Value>) -> bool {
    positions
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .any(|position| position.get("list").map(type_of) == Some("chatListArchive"))
        })
        .unwrap_or(false)
}

/// Локальный путь к файлу TDLib, если он уже скачан.
pub fn parse_file_path(file: &Value) -> Option<String> {
    file.get("local")
        .and_then(|local| local.get("path"))
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
}

/// Локальный путь к маленькому аватару, если TDLib уже скачал файл.
pub fn parse_photo_path(photo: &Value) -> Option<String> {
    if photo.is_null() {
        return None;
    }
    photo
        .get("small")
        .and_then(parse_file_path)
        .or_else(|| photo.get("big").and_then(parse_file_path))
}

pub fn chat_photo_file_id(photo: &Value) -> i32 {
    if photo.is_null() {
        return 0;
    }
    photo
        .get("small")
        .or_else(|| photo.get("big"))
        .and_then(|file| get_i64(file, "id"))
        .map(|id| id as i32)
        .unwrap_or(0)
}

pub fn parse_chat(value: &Value) -> ChatInfo {
    let chat_type = value.get("type").map(type_of).unwrap_or("");
    let order = value.get("positions").and_then(main_order).unwrap_or(0);
    let photo = value.get("photo");
    let photo_path = photo.and_then(parse_photo_path);
    let photo_file_id = photo.map(chat_photo_file_id).unwrap_or(0);

    let user_id = if chat_type == "chatTypePrivate" {
        value
            .get("type")
            .and_then(|t| get_i64(t, "user_id"))
            .unwrap_or(0)
    } else {
        0
    };

    ChatInfo {
        id: get_i64(value, "id").unwrap_or(0),
        title: get_str(value, "title").unwrap_or("Без названия").to_owned(),
        last_message: value
            .get("last_message")
            .and_then(|message| message.get("content"))
            .and_then(message_preview),
        unread_count: get_i64(value, "unread_count").unwrap_or(0).max(0) as u32,
        order,
        is_channel: chat_type == "chatTypeSupergroup"
            && value
                .get("type")
                .and_then(|kind| kind.get("is_channel"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
        is_forum: get_bool(value, "view_as_topics"),
        photo_path,
        photo_file_id,
        last_read_outbox_message_id: get_i64(value, "last_read_outbox_message_id").unwrap_or(0),
        is_pinned: value
            .get("positions")
            .and_then(main_is_pinned)
            .unwrap_or(false),
        is_archived: is_archived(value.get("positions")),
        user_id,
        // Присутствие приходит не в объекте chat, а в user: движок
        // заполняет поле из кеша пользователей.
        presence: String::new(),
    }
}

fn caption_text(content: &Value) -> Option<String> {
    content
        .get("caption")
        .and_then(|text| text.get("text"))
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// Короткое описание содержимого для списка чатов и превью сообщения.
pub fn message_preview(content: &Value) -> Option<String> {
    let kind = type_of(content);
    let text = match kind {
        "messageText" => content
            .get("text")
            .and_then(|text| text.get("text"))
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_owned),
        "messagePhoto" | "messageVideo" | "messageVoiceNote" | "messageAnimation" => {
            caption_text(content)
        }
        "messageDocument" => caption_text(content).or_else(|| {
            content
                .get("document")
                .and_then(|document| get_str(document, "file_name"))
                .map(str::to_owned)
        }),
        "messageAudio" => caption_text(content).or_else(|| {
            content
                .get("audio")
                .and_then(|audio| get_str(audio, "title"))
                .map(str::to_owned)
        }),
        "messageSticker" => content
            .get("sticker")
            .and_then(|sticker| get_str(sticker, "emoji"))
            .map(str::to_owned),
        "messageContact" => content.get("contact").map(|contact| {
            let name = format!(
                "{} {}",
                get_str(contact, "first_name").unwrap_or(""),
                get_str(contact, "last_name").unwrap_or("")
            );
            let name = name.trim();
            let phone = get_str(contact, "phone_number").unwrap_or("");
            match (name.is_empty(), phone.is_empty()) {
                (false, false) => format!("👤 {name}, {phone}"),
                (false, true) => format!("👤 {name}"),
                _ => format!("👤 {phone}"),
            }
        }),
        "messageLocation" => content.get("location").map(|location| {
            let latitude = location
                .get("latitude")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let longitude = location
                .get("longitude")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            format!("📍 {latitude:.4}, {longitude:.4}")
        }),
        "messagePoll" => content
            .get("poll")
            .and_then(|poll| get_str(poll, "question"))
            .map(|question| format!("📊 {question}")),
        "messageCall" => content.get("call").map(|call| {
            let duration = get_i64(call, "duration").unwrap_or(0);
            if duration > 0 {
                format!("📞 Звонок, {duration} с")
            } else {
                "📞 Звонок".to_owned()
            }
        }),
        _ => None,
    };

    let label = match kind {
        "messagePhoto" => "📷 Фото",
        "messageVideo" | "messageVideoNote" => "🎬 Видео",
        "messageDocument" => "📄 Документ",
        "messageAudio" => "🎵 Музыка",
        "messageVoiceNote" => "🎤 Голосовое сообщение",
        "messageAnimation" => "🎞 Gif",
        "messageSticker" => "Стикер",
        "messageLocation" => "📍 Геопозиция",
        "messageContact" => "👤 Контакт",
        "messagePoll" => "📊 Опрос",
        "messageCall" => "📞 Звонок",
        _ => "",
    };

    // Контакт, геопозиция, опрос и звонок уже содержат иконку и детали.
    if matches!(
        kind,
        "messageContact" | "messageLocation" | "messagePoll" | "messageCall"
    ) {
        return text.or_else(|| Some(label.to_owned()));
    }

    match (label, text) {
        ("", Some(text)) => Some(text),
        ("", None) => Some("Сообщение".to_owned()),
        ("messageSticker", Some(emoji)) => Some(emoji),
        (label, Some(text)) => Some(format!("{label}: {text}")),
        (label, None) => Some(label.to_owned()),
    }
}

struct MediaInfo {
    kind: MessageKind,
    path: Option<String>,
    file_name: Option<String>,
    duration: i64,
    width: i64,
    height: i64,
    file_id: i32,
}

fn file_id(file: &Value) -> i32 {
    get_i64(file, "id").unwrap_or(0) as i32
}

fn best_photo_size(photo: &Value) -> Option<&Value> {
    photo
        .get("sizes")
        .and_then(Value::as_array)?
        .iter()
        .filter(|size| size.get("photo").is_some())
        .max_by_key(|size| {
            get_i64(size, "width").unwrap_or(0) * get_i64(size, "height").unwrap_or(0)
        })
}

fn media_info(content: &Value) -> Option<MediaInfo> {
    let kind = type_of(content);
    match kind {
        "messagePhoto" => {
            let size = content.get("photo").and_then(best_photo_size);
            let file = size.and_then(|size| size.get("photo"));
            Some(MediaInfo {
                kind: MessageKind::Photo,
                path: file.and_then(parse_file_path),
                file_name: None,
                duration: 0,
                width: size.and_then(|size| get_i64(size, "width")).unwrap_or(0),
                height: size.and_then(|size| get_i64(size, "height")).unwrap_or(0),
                file_id: file.map(file_id).unwrap_or(0),
            })
        }
        "messageVideo" => {
            let video = content.get("video");
            let file = video.and_then(|video| video.get("video"));
            Some(MediaInfo {
                kind: MessageKind::Video,
                path: file.and_then(parse_file_path),
                file_name: video
                    .and_then(|video| get_str(video, "file_name"))
                    .map(str::to_owned),
                duration: video
                    .and_then(|video| get_i64(video, "duration"))
                    .unwrap_or(0),
                width: video.and_then(|video| get_i64(video, "width")).unwrap_or(0),
                height: video
                    .and_then(|video| get_i64(video, "height"))
                    .unwrap_or(0),
                file_id: file.map(file_id).unwrap_or(0),
            })
        }
        "messageVideoNote" => {
            let note = content.get("video_note");
            let file = note.and_then(|note| note.get("video"));
            Some(MediaInfo {
                kind: MessageKind::Video,
                path: file.and_then(parse_file_path),
                file_name: None,
                duration: note.and_then(|note| get_i64(note, "duration")).unwrap_or(0),
                width: note.and_then(|note| get_i64(note, "length")).unwrap_or(0),
                height: note.and_then(|note| get_i64(note, "length")).unwrap_or(0),
                file_id: file.map(file_id).unwrap_or(0),
            })
        }
        "messageDocument" => {
            let document = content.get("document");
            let file = document.and_then(|document| document.get("document"));
            Some(MediaInfo {
                kind: MessageKind::Document,
                path: file.and_then(parse_file_path),
                file_name: document
                    .and_then(|document| get_str(document, "file_name"))
                    .map(str::to_owned),
                duration: 0,
                width: 0,
                height: 0,
                file_id: file.map(file_id).unwrap_or(0),
            })
        }
        "messageAudio" => {
            let audio = content.get("audio");
            let file = audio.and_then(|audio| audio.get("audio"));
            Some(MediaInfo {
                kind: MessageKind::Audio,
                path: file.and_then(parse_file_path),
                file_name: audio
                    .and_then(|audio| get_str(audio, "file_name"))
                    .map(str::to_owned)
                    .or_else(|| {
                        audio
                            .and_then(|audio| get_str(audio, "title"))
                            .map(str::to_owned)
                    }),
                duration: audio
                    .and_then(|audio| get_i64(audio, "duration"))
                    .unwrap_or(0),
                width: 0,
                height: 0,
                file_id: file.map(file_id).unwrap_or(0),
            })
        }
        "messageVoiceNote" => {
            let voice = content.get("voice_note");
            let file = voice.and_then(|voice| voice.get("voice"));
            Some(MediaInfo {
                kind: MessageKind::Voice,
                path: file.and_then(parse_file_path),
                file_name: None,
                duration: voice
                    .and_then(|voice| get_i64(voice, "duration"))
                    .unwrap_or(0),
                width: 0,
                height: 0,
                file_id: file.map(file_id).unwrap_or(0),
            })
        }
        "messageSticker" => {
            let sticker = content.get("sticker");
            let file = sticker.and_then(|sticker| sticker.get("sticker"));
            Some(MediaInfo {
                kind: MessageKind::Sticker,
                path: file.and_then(parse_file_path),
                file_name: None,
                duration: 0,
                width: sticker
                    .and_then(|sticker| get_i64(sticker, "width"))
                    .unwrap_or(0),
                height: sticker
                    .and_then(|sticker| get_i64(sticker, "height"))
                    .unwrap_or(0),
                file_id: file.map(file_id).unwrap_or(0),
            })
        }
        "messageAnimation" => {
            let animation = content.get("animation");
            let file = animation.and_then(|animation| animation.get("animation"));
            Some(MediaInfo {
                kind: MessageKind::Animation,
                path: file.and_then(parse_file_path),
                file_name: animation
                    .and_then(|animation| get_str(animation, "file_name"))
                    .map(str::to_owned),
                duration: animation
                    .and_then(|animation| get_i64(animation, "duration"))
                    .unwrap_or(0),
                width: animation
                    .and_then(|animation| get_i64(animation, "width"))
                    .unwrap_or(0),
                height: animation
                    .and_then(|animation| get_i64(animation, "height"))
                    .unwrap_or(0),
                file_id: file.map(file_id).unwrap_or(0),
            })
        }
        "messageLocation" => Some(MediaInfo {
            kind: MessageKind::Location,
            path: None,
            file_name: None,
            duration: 0,
            width: 0,
            height: 0,
            file_id: 0,
        }),
        "messageContact" => Some(MediaInfo {
            kind: MessageKind::Contact,
            path: None,
            file_name: None,
            duration: 0,
            width: 0,
            height: 0,
            file_id: 0,
        }),
        "messagePoll" => Some(MediaInfo {
            kind: MessageKind::Poll,
            path: None,
            file_name: None,
            duration: 0,
            width: 0,
            height: 0,
            file_id: 0,
        }),
        "messageCall" => Some(MediaInfo {
            kind: MessageKind::Call,
            path: None,
            file_name: None,
            duration: content
                .get("call")
                .and_then(|call| get_i64(call, "duration"))
                .unwrap_or(0),
            width: 0,
            height: 0,
            file_id: 0,
        }),
        _ => None,
    }
}

/// Реакции из `message.interaction_info.reactions.reactions`.
pub fn parse_reactions(value: &Value) -> Vec<ReactionInfo> {
    let Some(reactions) = value
        .get("interaction_info")
        .and_then(|info| info.get("reactions"))
        .and_then(|reactions| reactions.get("reactions"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    reactions
        .iter()
        .filter_map(|reaction| {
            let kind = reaction.get("type")?;
            let emoji = match type_of(kind) {
                "reactionTypeEmoji" => get_str(kind, "emoji")?.to_owned(),
                "reactionTypeCustomEmoji" => {
                    format!("custom:{}", get_i64(kind, "custom_emoji_id")?)
                }
                _ => "⭐".to_owned(),
            };
            Some(ReactionInfo {
                emoji,
                count: get_i64(reaction, "total_count").unwrap_or(0).max(0) as u32,
                is_chosen: get_bool(reaction, "is_chosen"),
            })
        })
        .collect()
}

fn parse_reply_to(value: &Value) -> (i64, Option<String>) {
    match type_of(value) {
        "messageReplyToMessage" => {
            let id = get_i64(value, "message_id").unwrap_or(0);
            let preview = value.get("content").and_then(message_preview);
            (id, preview)
        }
        _ => (0, None),
    }
}

pub fn parse_message(
    value: &Value,
    users: &std::collections::HashMap<i64, UserInfo>,
    chats: &std::collections::HashMap<i64, ChatInfo>,
) -> MessageInfo {
    let sender = value.get("sender_id");
    let sender_name = match sender.map(type_of) {
        Some("messageSenderUser") => {
            let user_id = sender.and_then(|s| get_i64(s, "user_id")).unwrap_or(0);
            users.get(&user_id).map(full_name).unwrap_or_default()
        }
        Some("messageSenderChat") => {
            let chat_id = sender.and_then(|s| get_i64(s, "chat_id")).unwrap_or(0);
            chats
                .get(&chat_id)
                .map(|chat| chat.title.clone())
                .unwrap_or_default()
        }
        _ => String::new(),
    };

    let content = value.get("content");
    let media = content.and_then(media_info);
    let text = content
        .and_then(message_preview)
        .unwrap_or_else(|| "Сообщение".to_owned());
    let sending_state = value.get("sending_state").map(type_of).unwrap_or("");

    let (kind, media_path, file_name, duration, width, height, media_file_id) = media
        .map(|media| {
            (
                media.kind,
                media.path,
                media.file_name,
                media.duration,
                media.width,
                media.height,
                media.file_id,
            )
        })
        .unwrap_or((MessageKind::Text, None, None, 0, 0, 0, 0));

    let (reply_to_message_id, reply_preview) = value
        .get("reply_to")
        .map(parse_reply_to)
        .unwrap_or((0, None));
    let is_edited = get_i64(value, "edit_date").unwrap_or(0) > 0;
    let reactions = parse_reactions(value);

    MessageInfo {
        id: get_i64(value, "id").unwrap_or(0),
        chat_id: get_i64(value, "chat_id").unwrap_or(0),
        topic_id: message_topic_id(value),
        sender_name,
        text,
        kind,
        media_path,
        file_name,
        duration,
        width,
        height,
        media_file_id,
        date: get_i64(value, "date").unwrap_or(0),
        is_outgoing: get_bool(value, "is_outgoing"),
        is_pending: sending_state == "messageSendingStatePending",
        is_failed: sending_state == "messageSendingStateFailed",
        reply_to_message_id,
        reply_preview,
        is_edited,
        reactions,
    }
}

pub fn full_name(user: &UserInfo) -> String {
    let name = format!("{} {}", user.first_name, user.last_name);
    let name = name.trim();
    if name.is_empty() {
        user.username.clone()
    } else {
        name.to_owned()
    }
}

pub fn chat_list_main() -> Value {
    json!({"@type": "chatListMain"})
}

pub fn parse_available_gifts(value: &Value) -> Vec<GiftInfo> {
    value
        .get("gifts")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let gift = item.get("gift")?;
                    let id = get_i64(gift, "id").unwrap_or(0);
                    let title = get_str(item, "title")
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| "Подарок".to_owned());
                    Some(GiftInfo {
                        id,
                        title,
                        star_count: get_i64(gift, "star_count").unwrap_or(0),
                        is_premium: get_bool(gift, "is_premium"),
                        is_for_birthday: get_bool(gift, "is_for_birthday"),
                        resale_count: get_i64(item, "resale_count").unwrap_or(0).max(0) as u32,
                        is_nft: get_i64(item, "resale_count").unwrap_or(0) > 0
                            || get_i64(gift, "upgrade_star_count").unwrap_or(0) > 0,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn parse_received_gifts(value: &Value) -> Vec<ReceivedGiftInfo> {
    value
        .get("gifts")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let gift_wrap = item.get("gift")?;
                    let (title, is_upgraded) = match type_of(gift_wrap) {
                        "sentGiftUpgraded" => {
                            let g = gift_wrap.get("gift");
                            let title = g
                                .and_then(|v| get_str(v, "title"))
                                .filter(|s| !s.is_empty())
                                .map(str::to_owned)
                                .or_else(|| {
                                    g.and_then(|v| get_str(v, "name"))
                                        .filter(|s| !s.is_empty())
                                        .map(str::to_owned)
                                })
                                .unwrap_or_else(|| "NFT подарок".to_owned());
                            (title, true)
                        }
                        "sentGiftRegular" => {
                            let g = gift_wrap.get("gift");
                            let stars = g.and_then(|v| get_i64(v, "star_count")).unwrap_or(0);
                            let title = if stars > 0 {
                                format!("Подарок ⭐️{stars}")
                            } else {
                                "Подарок".to_owned()
                            };
                            (title, false)
                        }
                        _ => ("Подарок".to_owned(), false),
                    };
                    let sender_name = item
                        .get("sender_id")
                        .and_then(|s| match type_of(s) {
                            "messageSenderUser" => {
                                get_i64(s, "user_id").map(|id| format!("ID {id}"))
                            }
                            "messageSenderChat" => {
                                get_i64(s, "chat_id").map(|id| format!("Чат {id}"))
                            }
                            _ => None,
                        })
                        .unwrap_or_default();
                    Some(ReceivedGiftInfo {
                        received_gift_id: get_str(item, "received_gift_id")
                            .unwrap_or("")
                            .to_owned(),
                        title,
                        is_upgraded,
                        is_saved: get_bool(item, "is_saved"),
                        sender_name,
                        date: get_i64(item, "date").unwrap_or(0),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}
