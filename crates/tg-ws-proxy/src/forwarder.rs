//! Режим клиента: подключение к УДАЛЁННОМУ WebSocket-мосту и прокачка
//! TDLib JSON в обе стороны, с автоматическим реконнектом
//! (экспоненциальный backoff + джиттер, сброс после успеха, лимит попыток).

use crate::{BackoffPolicy, Upstream};
use futures_util::{SinkExt, StreamExt};
use std::sync::Arc;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::protocol::Message;

/// Запускает forwarder до остановки через `stop_rx` (watch = true).
/// Возвращает ошибку, если попытки реконнекта исчерпаны.
pub async fn run_forwarder(
    url: String,
    upstream: Arc<dyn Upstream>,
    auth_token: Option<String>,
    policy: BackoffPolicy,
    mut stop_rx: watch::Receiver<bool>,
) -> Result<(), String> {
    let mut attempt: u32 = 0;
    loop {
        if *stop_rx.borrow() {
            return Ok(());
        }
        tokio::select! {
            changed = stop_rx.changed() => {
                if changed.is_err() || *stop_rx.borrow() {
                    return Ok(());
                }
            }
            connected = tokio_tungstenite::connect_async(url.clone()) => {
                match connected {
                    Ok((mut ws, _response)) => {
                        if let Some(token) = auth_token.as_ref() {
                            let auth = serde_json::json!({"@type": "auth", "token": token});
                            if ws.send(Message::text(auth.to_string())).await.is_err() {
                                attempt = next_attempt(&policy, attempt, "auth send").await?;
                                continue;
                            }
                        }
                        // Успешное соединение сбрасывает счётчик backoff.
                        attempt = 0;
                        match pipe(&mut ws, &upstream, &mut stop_rx).await {
                            Ok(()) => return Ok(()),
                            Err(error) => {
                                attempt = next_attempt(&policy, attempt, &error).await?;
                            }
                        }
                    }
                    Err(error) => {
                        attempt = next_attempt(&policy, attempt, &format!("connect: {error}")).await?;
                    }
                }
            }
        }
    }
}

/// Задержка перед следующей попыткой; Err — попытки исчерпаны (конечный
/// реконнект-цикл — защита от бесконечного повтора).
async fn next_attempt(policy: &BackoffPolicy, attempt: u32, reason: &str) -> Result<u32, String> {
    let Some(delay) = policy.delay(attempt) else {
        return Err(format!(
            "forwarder: попытки исчерпаны, последняя ошибка: {reason}"
        ));
    };
    tokio::time::sleep(delay).await;
    Ok(attempt + 1)
}

/// Двусторонняя прокачка: удалённый WS ↔ локальный upstream.
async fn pipe<S: AsyncRead + AsyncWrite + Unpin>(
    ws: &mut tokio_tungstenite::WebSocketStream<S>,
    upstream: &Arc<dyn Upstream>,
    stop_rx: &mut watch::Receiver<bool>,
) -> Result<(), String> {
    let mut receiver = upstream
        .subscribe()
        .map_err(|e| format!("подписка на upstream: {e}"))?;
    loop {
        tokio::select! {
            changed = stop_rx.changed() => {
                if changed.is_err() || *stop_rx.borrow() {
                    let _ = ws.close(None).await;
                    return Ok(());
                }
            }
            frame = ws.next() => {
                match frame {
                    Some(Ok(Message::Text(text))) => {
                        upstream.send(text.as_str())?;
                    }
                    Some(Ok(Message::Close(_))) | None => {
                        return Err("удалённый мост закрыл соединение".to_string());
                    }
                    Some(Ok(Message::Ping(_))) => {
                        // Pong формирует tungstenite автоматически.
                    }
                    Some(Ok(_)) => {
                        return Err("удалённый мост прислал бинарный кадр".to_string());
                    }
                    Some(Err(error)) => {
                        return Err(format!("ws: {error}"));
                    }
                }
            }
            inbound = receiver.recv() => {
                match inbound {
                    Ok(text) => {
                        ws.send(Message::text(text)).await
                            .map_err(|e| format!("исходящая отправка: {e}"))?;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(missed)) => {
                        return Err(format!("upstream отстал на {missed} сообщений"));
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                        return Err("upstream закрыл канал".to_string());
                    }
                }
            }
        }
    }
}

/// Справочное имя протокола (используется в доках).
pub const PROTOCOL_NOTE: &str =
    "WebSocket — транспорт для TDLib JSON; MTProto остаётся внутри TDLib";

/// Быстрый backoff для тестов реконнекта.
#[cfg(test)]
pub(crate) const TEST_BACKOFF: BackoffPolicy = BackoffPolicy {
    initial: std::time::Duration::from_millis(50),
    max: std::time::Duration::from_millis(200),
    multiplier: 1.5,
    max_attempts: Some(10),
};
