//! WebSocket-сервер моста: приём сессий, heartbeat, лимиты, маршрутизация
//! ответов TDLib по `@extra` и broadcast обновлений.

use crate::{Upstream, UpstreamFactory, WsProxyConfig, WsProxyStats};
use futures_util::{SinkExt, StreamExt};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Message, WebSocketConfig};

/// Общее состояние сервера (внутри tokio-рантайма).
pub(crate) struct ServerShared {
    pub config: WsProxyConfig,
    pub stats: Arc<WsProxyStats>,
    pub upstream: Mutex<Arc<dyn Upstream>>,
    pub sessions: Mutex<HashMap<u64, mpsc::Sender<String>>>,
    /// `@extra` → id сессии, ожидающей этот ответ.
    pub pending: Mutex<HashMap<String, u64>>,
    next_session_id: AtomicU64,
}

impl ServerShared {
    fn new(config: WsProxyConfig, stats: Arc<WsProxyStats>, upstream: Arc<dyn Upstream>) -> Self {
        Self {
            config,
            stats,
            upstream: Mutex::new(upstream),
            sessions: Mutex::new(HashMap::new()),
            pending: Mutex::new(HashMap::new()),
            next_session_id: AtomicU64::new(1),
        }
    }

    /// Рассылка всем сессиям; возвращает число доставок (для статистики).
    fn broadcast(&self, text: &str) -> usize {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions.retain(|_, sender| sender.try_send(text.to_string()).is_ok());
        sessions.len()
    }

    fn drop_session(&self, id: u64) {
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.remove(&id);
        }
        if let Ok(mut pending) = self.pending.lock() {
            pending.retain(|_, session| *session != id);
        }
        self.stats.sessions_active.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Главная точка входа сервера. Работает до graceful-остановки (`stop`)
/// или фатальной ошибки.
pub(crate) async fn serve(
    config: WsProxyConfig,
    factory: UpstreamFactory,
    stats: Arc<WsProxyStats>,
    mut stop_rx: watch::Receiver<bool>,
) -> Result<(), String> {
    let addr: SocketAddr = config
        .bind
        .parse()
        .map_err(|e| format!("некорректный bind адрес {:?}: {e}", config.bind))?;
    let listener = bind_reuse(addr).map_err(|e| format!("не открыть {addr}: {e}"))?;

    let upstream: Arc<dyn Upstream> = factory()?;
    let shared = Arc::new(ServerShared::new(config, Arc::clone(&stats), upstream));

    // Канал жалоб сессий/роутера на смерть upstream.
    let (failure_tx, mut failure_rx) = mpsc::channel::<String>(32);
    spawn_router(Arc::clone(&shared), failure_tx.clone());

    stats.start();
    let reconnect_policy = shared.config.reconnect.clone();

    loop {
        tokio::select! {
            changed = stop_rx.changed() => {
                if changed.is_err() || *stop_rx.borrow() {
                    // Graceful: закрыть все сессии (их задачи отправят Close 1001).
                    if let Ok(mut sessions) = shared.sessions.lock() {
                        sessions.clear();
                    }
                    tokio::time::sleep(Duration::from_millis(150)).await;
                    return Ok(());
                }
            }
            failure = failure_rx.recv() => {
                match failure {
                    Some(error) => {
                        shared.stats.set_error(format!("upstream: {error}"));
                        shared.stats.errors.fetch_add(1, Ordering::Relaxed);
                        shared.broadcast("{\"@type\":\"rgwsUpstreamReconnecting\"}");
                        match reconnect_upstream(&shared, &factory, &reconnect_policy).await {
                            Ok(()) => {
                                shared.stats.upstream_reconnects.fetch_add(1, Ordering::Relaxed);
                                shared.broadcast("{\"@type\":\"rgwsUpstreamRestored\"}");
                                spawn_router(Arc::clone(&shared), failure_tx.clone());
                            }
                            Err(fatal) => {
                                let message = format!("upstream недоступен: {fatal}");
                                shared.stats.set_error(message.clone());
                                return Err(message);
                            }
                        }
                    }
                    None => return Ok(()),
                }
            }
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, _peer)) => {
                        let shared = Arc::clone(&shared);
                        let failure_tx = failure_tx.clone();
                        tokio::spawn(async move {
                            if let Err(error) = handle_connection(shared, stream, failure_tx).await {
                                // Ошибки протокола — нормальная часть жизни WS.
                                let _ = error;
                            }
                        });
                    }
                    Err(error) => {
                        shared.stats.errors.fetch_add(1, Ordering::Relaxed);
                        shared.stats.set_error(format!("accept: {error}"));
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                }
            }
        }
    }
}

/// Восстановление upstream с экспоненциальным backoff. Защита от бесконечных
/// реконнектов — `BackoffPolicy::max_attempts`.
async fn reconnect_upstream(
    shared: &ServerShared,
    factory: &UpstreamFactory,
    policy: &crate::BackoffPolicy,
) -> Result<(), String> {
    let mut attempt = 0u32;
    loop {
        let Some(delay) = policy.delay(attempt) else {
            return Err(format!("исчерпаны попытки восстановления ({attempt})"));
        };
        tokio::time::sleep(delay).await;
        match factory() {
            Ok(upstream) => {
                if let Ok(mut slot) = shared.upstream.lock() {
                    *slot = upstream;
                }
                return Ok(());
            }
            Err(error) => {
                shared
                    .stats
                    .set_error(format!("переподключение upstream: {error}"));
                attempt += 1;
            }
        }
    }
}

fn bind_reuse(addr: SocketAddr) -> std::io::Result<TcpListener> {
    let domain = if addr.is_ipv4() {
        socket2::Domain::IPV4
    } else {
        socket2::Domain::IPV6
    };
    let socket = socket2::Socket::new(domain, socket2::Type::STREAM, None)?;
    socket.set_reuse_address(true)?;
    socket.bind(&addr.into())?;
    socket.listen(128)?;
    socket.set_nonblocking(true)?;
    TcpListener::from_std(socket.into())
}

fn spawn_router(shared: Arc<ServerShared>, failure_tx: mpsc::Sender<String>) {
    tokio::spawn(async move {
        let mut receiver = {
            let upstream = shared.upstream.lock().unwrap_or_else(|e| e.into_inner());
            upstream.subscribe().expect("upstream подписка")
        };
        loop {
            match receiver.recv().await {
                Ok(text) => route_message(&shared, &text),
                Err(tokio::sync::broadcast::error::RecvError::Lagged(missed)) => {
                    shared.stats.errors.fetch_add(1, Ordering::Relaxed);
                    shared
                        .stats
                        .set_error(format!("роутер отстал на {missed} сообщений"));
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    let _ = failure_tx.send("канал upstream закрыт".to_string()).await;
                    return;
                }
            }
        }
    });
}

fn route_message(shared: &ServerShared, text: &str) {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        // Ответ upstream не является JSON — в TDLib такого не бывает,
        // но терять сессии из-за этого нельзя.
        shared.stats.errors.fetch_add(1, Ordering::Relaxed);
        return;
    };
    let tag = value
        .get("@extra")
        .map(|extra| serde_json::to_string(extra).unwrap_or_default());
    if let Some(tag) = tag
        && !tag.is_empty()
    {
        let session = shared
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&tag);
        if let Some(session_id) = session
            && deliver_to_session(shared, session_id, text)
        {
            shared.stats.responses_out.fetch_add(1, Ordering::Relaxed);
            return;
        }
    }
    // Обновление (или ответ без владельца) — всем сессиям.
    let delivered = shared.broadcast(text);
    shared
        .stats
        .updates_broadcast
        .fetch_add(delivered as u64, Ordering::Relaxed);
}

fn deliver_to_session(shared: &ServerShared, session_id: u64, text: &str) -> bool {
    let sender = shared
        .sessions
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&session_id)
        .cloned();
    match sender {
        Some(sender) => sender.try_send(text.to_string()).is_ok(),
        None => false,
    }
}

async fn handle_connection(
    shared: Arc<ServerShared>,
    stream: tokio::net::TcpStream,
    failure_tx: mpsc::Sender<String>,
) -> Result<(), String> {
    let frame_limit = shared.config.max_frame_bytes;
    let mut ws_config = WebSocketConfig::default();
    ws_config.max_message_size = Some(frame_limit);
    ws_config.max_frame_size = Some(frame_limit);
    let mut ws: WebSocketStream<tokio::net::TcpStream> =
        tokio_tungstenite::accept_async_with_config(stream, Some(ws_config))
            .await
            .map_err(|e| format!("handshake: {e}"))?;

    if (shared.stats.sessions_active.load(Ordering::Relaxed) as usize) >= shared.config.max_sessions
    {
        let _ = ws
            .send(Message::Close(Some(CloseFrame {
                code: CloseCode::Again,
                reason: "Too many sessions".into(),
            })))
            .await;
        shared.stats.errors.fetch_add(1, Ordering::Relaxed);
        return Ok(());
    }

    // Авторизация токеном: первое сообщение должно быть
    // {"@type":"auth","token":"..."} (если токен настроен).
    if let Some(expected) = shared.config.auth_token.clone()
        && !expected.is_empty()
    {
        let authorized = tokio::time::timeout(Duration::from_secs(10), ws.next()).await;
        match authorized {
            Ok(Some(Ok(Message::Text(text)))) => {
                let ok = serde_json::from_str::<serde_json::Value>(&text)
                    .ok()
                    .map(|v| {
                        let token_ok =
                            v.get("token").and_then(|t| t.as_str()) == Some(expected.as_str());
                        let type_ok = v.get("@type").and_then(|t| t.as_str()) == Some("auth");
                        token_ok && type_ok
                    })
                    .unwrap_or(false);
                if !ok {
                    let _ = ws
                        .send(Message::Close(Some(CloseFrame {
                            code: CloseCode::Policy,
                            reason: "Unauthorized".into(),
                        })))
                        .await;
                    shared.stats.errors.fetch_add(1, Ordering::Relaxed);
                    shared.stats.set_error("сессия отклонена: неверный токен");
                    return Ok(());
                }
            }
            _ => {
                shared.stats.errors.fetch_add(1, Ordering::Relaxed);
                return Ok(());
            }
        }
    }

    let session_id = shared.next_session_id.fetch_add(1, Ordering::Relaxed);
    let (tx, mut rx) = mpsc::channel::<String>(shared.config.session_queue);
    if let Ok(mut sessions) = shared.sessions.lock() {
        sessions.insert(session_id, tx);
    }
    shared.stats.sessions_total.fetch_add(1, Ordering::Relaxed);
    shared.stats.sessions_active.fetch_add(1, Ordering::Relaxed);

    let result = run_session(&shared, &mut ws, session_id, &mut rx, &failure_tx).await;
    shared.drop_session(session_id);
    result
}

async fn run_session(
    shared: &ServerShared,
    ws: &mut WebSocketStream<tokio::net::TcpStream>,
    session_id: u64,
    rx: &mut mpsc::Receiver<String>,
    failure_tx: &mpsc::Sender<String>,
) -> Result<(), String> {
    let interval = shared.config.heartbeat_interval;
    let timeout = shared.config.heartbeat_timeout;
    let mut heartbeat = tokio::time::interval(interval);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut last_activity = Instant::now();
    let mut request_counter: u64 = 0;

    loop {
        tokio::select! {
            frame = ws.next() => {
                match frame {
                    Some(Ok(Message::Text(text))) => {
                        last_activity = Instant::now();
                        handle_request(shared, ws, session_id, &text, &mut request_counter, failure_tx).await?;
                    }
                    Some(Ok(Message::Ping(_))) => {
                        // Pong отвечает сама tungstenite при следующей отправке.
                        last_activity = Instant::now();
                    }
                    Some(Ok(Message::Pong(_))) => {
                        last_activity = Instant::now();
                    }
                    Some(Ok(Message::Close(_))) | None => {
                        let _ = ws.close(None).await;
                        return Ok(());
                    }
                    Some(Ok(_)) => {
                        // Binary/Frame: TDLib JSON — текстовый протокол.
                        shared.stats.errors.fetch_add(1, Ordering::Relaxed);
                        let _ = ws.send(Message::Close(Some(
                            CloseFrame {
                                code: CloseCode::Unsupported,
                                reason: "TDLib JSON is text-only".into(),
                            },
                        ))).await;
                        return Ok(());
                    }
                    Some(Err(error)) => {
                        shared.stats.errors.fetch_add(1, Ordering::Relaxed);
                        return Err(format!("session {session_id}: {error}"));
                    }
                }
            }
            outbound = rx.recv() => {
                match outbound {
                    Some(text) => {
                        if ws.send(Message::text(text)).await.is_err() {
                            return Err(format!("session {session_id}: исходящая отправка не удалась"));
                        }
                    }
                    None => {
                        // Сервер останавливается — прощаемся корректно.
                        let _ = ws.send(Message::Close(Some(
                            CloseFrame {
                                code: CloseCode::Away,
                                reason: "Server shutdown".into(),
                            },
                        ))).await;
                        return Ok(());
                    }
                }
            }
            _ = heartbeat.tick() => {
                if last_activity.elapsed() > interval + timeout {
                    shared.stats.errors.fetch_add(1, Ordering::Relaxed);
                    let _ = ws.send(Message::Close(Some(
                        CloseFrame {
                            code: CloseCode::Away,
                            reason: "Heartbeat timeout".into(),
                        },
                    ))).await;
                    return Ok(());
                }
                if ws.send(Message::Ping(Vec::new().into())).await.is_err() {
                    return Err(format!("session {session_id}: ping не доставлен"));
                }
            }
        }
    }
}

async fn handle_request(
    shared: &ServerShared,
    ws: &mut WebSocketStream<tokio::net::TcpStream>,
    session_id: u64,
    text: &str,
    request_counter: &mut u64,
    failure_tx: &mpsc::Sender<String>,
) -> Result<(), String> {
    let parsed: Result<serde_json::Value, _> = serde_json::from_str(text);
    let mut value = match parsed {
        Ok(value) => value,
        Err(error) => {
            shared.stats.errors.fetch_add(1, Ordering::Relaxed);
            let notice = serde_json::json!({
                "@type": "rgwsError",
                "message": format!("запрос не является JSON: {error}")
            });
            let _ = ws.send(Message::text(notice.to_string())).await;
            return Ok(());
        }
    };
    let Some(object) = value.as_object_mut() else {
        shared.stats.errors.fetch_add(1, Ordering::Relaxed);
        let notice = serde_json::json!({
            "@type": "rgwsError",
            "message": "запрос должен быть JSON-объектом"
        });
        let _ = ws.send(Message::text(notice.to_string())).await;
        return Ok(());
    };
    let tag = match object.get("@extra") {
        // TDLib возвращает @extra дословно: ключ карты — сериализованное
        // исходное значение, сам объект не изменяется.
        Some(extra) => serde_json::to_string(extra).unwrap_or_default(),
        None => {
            *request_counter += 1;
            let generated = format!("rgws-{session_id}-{request_counter}");
            object.insert("@extra".to_string(), serde_json::json!(generated));
            serde_json::to_string(&serde_json::json!(generated)).unwrap_or_default()
        }
    };
    shared
        .pending
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(tag, session_id);

    let upstream = shared
        .upstream
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    match upstream.send(&value.to_string()) {
        Ok(()) => {
            shared.stats.requests_in.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }
        Err(error) => {
            shared.stats.errors.fetch_add(1, Ordering::Relaxed);
            let _ = failure_tx.try_send(format!("send: {error}"));
            let notice = serde_json::json!({
                "@type": "rgwsError",
                "message": format!("upstream недоступен: {error}")
            });
            let _ = ws.send(Message::text(notice.to_string())).await;
            Ok(())
        }
    }
}
