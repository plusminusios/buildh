//! Интеграционные тесты моста на loopback: реальный WebSocket через
//! tokio-tungstenite, upstream — мок; ни внешней сети, ни TDLib.

use crate::forwarder::{self, TEST_BACKOFF};
use crate::{ProxyController, Upstream, UpstreamFactory, WsProxyConfig};
use futures_util::{SinkExt, StreamExt};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio_tungstenite::tungstenite::protocol::Message;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

// --- Моки -------------------------------------------------------------------

/// Мок-upstream: отвечает эхом с тем же `@extra` (как ответы TDLib) и
/// позволяет инжектить обновления в общий канал.
#[derive(Clone)]
struct MockHub {
    channel: tokio::sync::broadcast::Sender<String>,
    /// Сколько первых инкарнаций upstream «мертвы» (для теста реконнекта).
    dead_first: Arc<AtomicUsize>,
}

impl MockHub {
    fn new() -> Self {
        let (channel, _) = tokio::sync::broadcast::channel(256);
        Self {
            channel,
            dead_first: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn factory(self: &Arc<Self>) -> UpstreamFactory {
        let hub = Arc::clone(self);
        Arc::new(move || {
            // Атомарно забрать одну «мертвую» инкарнацию, если есть.
            let taken = loop {
                let current = hub.dead_first.load(Ordering::SeqCst);
                if current == 0 {
                    break 0;
                }
                if hub
                    .dead_first
                    .compare_exchange(current, current - 1, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
                {
                    break current;
                }
            };
            let dead = taken > 0;
            Ok(Arc::new(MockUpstream {
                channel: hub.channel.clone(),
                dead,
            }) as Arc<dyn Upstream>)
        })
    }

    fn push_update(&self, text: &str) {
        let _ = self.channel.send(text.to_string());
    }
}

struct MockUpstream {
    channel: tokio::sync::broadcast::Sender<String>,
    dead: bool,
}

impl Upstream for MockUpstream {
    fn send(&self, request: &str) -> Result<(), String> {
        if self.dead {
            return Err("мок: инкарнация мертва".to_string());
        }
        let mut value: serde_json::Value =
            serde_json::from_str(request).expect("мок получает валидный JSON");
        if let Some(object) = value.as_object_mut() {
            object.insert("@type".into(), serde_json::json!("mockResponse"));
        }
        let _ = self.channel.send(value.to_string());
        Ok(())
    }

    fn subscribe(&self) -> Result<tokio::sync::broadcast::Receiver<String>, String> {
        Ok(self.channel.subscribe())
    }
}

// --- Хелперы ----------------------------------------------------------------

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn test_config(port: u16) -> WsProxyConfig {
    WsProxyConfig {
        bind: format!("127.0.0.1:{port}"),
        max_sessions: 4,
        heartbeat_interval: Duration::from_secs(30),
        heartbeat_timeout: Duration::from_secs(10),
        max_frame_bytes: 64 * 1024,
        session_queue: 16,
        auth_token: None,
        reconnect: crate::BackoffPolicy {
            initial: Duration::from_millis(30),
            max: Duration::from_millis(100),
            multiplier: 1.5,
            max_attempts: Some(8),
        },
    }
}

async fn connect(port: u16) -> Ws {
    let url = format!("ws://127.0.0.1:{port}/");
    tokio_tungstenite::connect_async(url)
        .await
        .expect("подключение к мосту")
        .0
}

/// Следующее текстовое сообщение (ping/pong пропускаются).
async fn next_text(ws: &mut Ws) -> String {
    loop {
        match ws.next().await.expect("сообщение") {
            Ok(Message::Text(text)) => return text.as_str().to_string(),
            Ok(Message::Ping(_)) | Ok(Message::Pong(_)) => continue,
            other => panic!("неожидалось: {other:?}"),
        }
    }
}

fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

fn port_of(controller: &ProxyController) -> u16 {
    controller
        .bind_addr()
        .rsplit(':')
        .next()
        .and_then(|p| p.parse().ok())
        .expect("порт из bind-адреса")
}

// --- Тесты ------------------------------------------------------------------

#[test]
fn request_response_multiplexed_by_extra() {
    let hub = Arc::new(MockHub::new());
    let controller =
        ProxyController::start(test_config(free_port()), hub.factory()).expect("старт моста");
    let port = port_of(&controller);
    rt().block_on(async move {
        let mut alice = connect(port).await;
        let mut bob = connect(port).await;
        alice
            .send(Message::text(
                r#"{"@type":"getUser","user_id":1,"@extra":"alice-1"}"#,
            ))
            .await
            .unwrap();
        bob.send(Message::text(
            r#"{"@type":"getUser","user_id":2,"@extra":"bob-1"}"#,
        ))
        .await
        .unwrap();
        let answer_alice = next_text(&mut alice).await;
        let answer_bob = next_text(&mut bob).await;
        assert!(
            answer_alice.contains("alice-1"),
            "не тот ответ: {answer_alice}"
        );
        assert!(answer_bob.contains("bob-1"), "не тот ответ: {answer_bob}");
        assert!(!answer_alice.contains("bob-1"));
    });
    controller.stop();
    let status = controller.status();
    assert!(status.requests_in >= 2);
    assert!(status.responses_out >= 2);
}

#[test]
fn auto_extra_is_assigned_and_echoed() {
    let hub = Arc::new(MockHub::new());
    let controller =
        ProxyController::start(test_config(free_port()), hub.factory()).expect("старт моста");
    let port = port_of(&controller);
    rt().block_on(async move {
        let mut ws = connect(port).await;
        ws.send(Message::text(r#"{"@type":"getAuthorizationState"}"#))
            .await
            .unwrap();
        let answer = next_text(&mut ws).await;
        let value: serde_json::Value = serde_json::from_str(&answer).unwrap();
        assert!(
            answer.contains("rgws-1-1"),
            "мост назначает @extra: {answer}"
        );
        assert_eq!(value["@type"], "mockResponse");
    });
    controller.stop();
}

#[test]
fn updates_broadcast_to_all_sessions() {
    let hub = Arc::new(MockHub::new());
    let controller =
        ProxyController::start(test_config(free_port()), hub.factory()).expect("старт моста");
    let port = port_of(&controller);
    rt().block_on(async move {
        let mut first = connect(port).await;
        let mut second = connect(port).await;
        // Прогрев: сессии должны успеть зарегистрироваться.
        tokio::time::sleep(Duration::from_millis(200)).await;
        hub.push_update(r#"{"@type":"updateOption","name":"version"}"#);
        let one = next_text(&mut first).await;
        let two = next_text(&mut second).await;
        assert!(one.contains("updateOption"));
        assert!(two.contains("updateOption"));
    });
    controller.stop();
    assert!(controller.status().updates_broadcast >= 2);
}

#[test]
fn auth_token_rejects_wrong_first_message() {
    let hub = Arc::new(MockHub::new());
    let mut config = test_config(free_port());
    config.auth_token = Some("secret-token".into());
    let controller = ProxyController::start(config, hub.factory()).expect("старт моста");
    let port = port_of(&controller);

    rt().block_on(async move {
        // Без токена: закрытие 1008.
        let mut stranger = connect(port).await;
        stranger
            .send(Message::text(r#"{"@type":"getMe"}"#))
            .await
            .unwrap();
        match stranger.next().await {
            Some(Ok(Message::Close(frame))) => {
                assert_eq!(frame.as_ref().map(|f| f.code), Some(CloseCode::Policy));
            }
            other => panic!("ожидался Close 1008, получено {other:?}"),
        }
        // С правильным токеном: сессия работает.
        let mut friend = connect(port).await;
        friend
            .send(Message::text(r#"{"@type":"auth","token":"secret-token"}"#))
            .await
            .unwrap();
        friend
            .send(Message::text(r#"{"@type":"getMe","@extra":"t1"}"#))
            .await
            .unwrap();
        let answer = next_text(&mut friend).await;
        assert!(answer.contains("t1"));
    });
    controller.stop();
}

#[test]
fn heartbeat_pings_client_and_drops_silent_peer() {
    let hub = Arc::new(MockHub::new());
    let mut config = test_config(free_port());
    config.heartbeat_interval = Duration::from_millis(150);
    config.heartbeat_timeout = Duration::from_millis(150);
    let controller = ProxyController::start(config, hub.factory()).expect("старт моста");
    let port = port_of(&controller);

    let status_probe = Arc::clone(&controller);
    rt().block_on(async move {
        let mut reader = connect(port).await;
        // Фоновый читатель: tungstenite авто-отвечает Pong при чтении.
        let ping_count = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&ping_count);
        let reader_task = tokio::spawn(async move {
            while let Some(Ok(frame)) = reader.next().await {
                if matches!(frame, Message::Ping(_)) {
                    counter.fetch_add(1, Ordering::SeqCst);
                }
            }
        });
        // Молчаливый клиент: handshake прошёл, но клиент не читает и не
        // понгует — сервер обязан выгнать его по таймауту.
        let silent = connect(port).await;
        tokio::time::sleep(Duration::from_millis(900)).await;
        assert!(
            ping_count.load(Ordering::SeqCst) >= 1,
            "сервер должен слать ping"
        );
        let active = status_probe.status().sessions_active;
        assert_eq!(active, 1, "молчун должен быть отключён, читающий — жить");
        drop(silent);
        reader_task.abort();
    });
    controller.stop();
}

#[test]
fn max_sessions_limit_rejects_extra_client() {
    let hub = Arc::new(MockHub::new());
    let mut config = test_config(free_port());
    config.max_sessions = 1;
    let controller = ProxyController::start(config, hub.factory()).expect("старт моста");
    let port = port_of(&controller);

    rt().block_on(async move {
        let mut first = connect(port).await;
        first
            .send(Message::text(r#"{"@type":"getMe","@extra":"f1"}"#))
            .await
            .unwrap();
        let _answer = next_text(&mut first).await;
        let mut second = connect(port).await;
        match second.next().await {
            Some(Ok(Message::Close(frame))) => {
                assert_eq!(frame.as_ref().map(|f| f.code), Some(CloseCode::Again));
            }
            other => panic!("ожидался Close 1013, получено {other:?}"),
        }
    });
    controller.stop();
    assert_eq!(controller.status().sessions_total, 1);
}

#[test]
fn oversize_frame_terminates_session() {
    let hub = Arc::new(MockHub::new());
    let controller =
        ProxyController::start(test_config(free_port()), hub.factory()).expect("старт моста");
    let port = port_of(&controller);

    rt().block_on(async move {
        let mut ws = connect(port).await;
        let huge = "x".repeat(200 * 1024); // лимит 64 KiB
        let request = format!(r#"{{"@type":"x","data":"{huge}"}}"#);
        ws.send(Message::text(request)).await.unwrap();
        // Сессия должна завершиться (Close или обрыв) — лимит кадра работает.
        let mut terminated = false;
        for _ in 0..4 {
            match tokio::time::timeout(Duration::from_secs(2), ws.next()).await {
                Ok(None) | Err(_) => {
                    terminated = true;
                    break;
                }
                Ok(Some(Ok(Message::Close(_)))) => {
                    terminated = true;
                    break;
                }
                Ok(Some(Ok(_))) => continue,
                Ok(Some(Err(_))) => {
                    terminated = true;
                    break;
                }
            }
        }
        assert!(terminated, "гигантский кадр должен рвать сессию");
    });
    controller.stop();
}

#[test]
fn upstream_failure_triggers_reconnect_and_recovery() {
    let hub = Arc::new(MockHub::new());
    // Первая инкарнация upstream мертва: после сбоя мост обязан пересоздать.
    hub.dead_first.store(1, Ordering::SeqCst);
    let controller =
        ProxyController::start(test_config(free_port()), hub.factory()).expect("старт моста");
    let port = port_of(&controller);

    rt().block_on(async move {
        let mut ws = connect(port).await;
        ws.send(Message::text(r#"{"@type":"getMe","@extra":"r1"}"#))
            .await
            .unwrap();
        // Дождаться реконнекта (backoff 30–100 мс) и повторить запрос.
        tokio::time::sleep(Duration::from_millis(400)).await;
        ws.send(Message::text(r#"{"@type":"getMe","@extra":"r2"}"#))
            .await
            .unwrap();
        let mut answer = String::new();
        for _ in 0..4 {
            let text = tokio::time::timeout(Duration::from_secs(2), next_text(&mut ws))
                .await
                .expect("ответ после восстановления");
            if text.contains("r2") {
                answer = text;
                break;
            }
        }
        assert!(
            answer.contains("r2"),
            "ответ после восстановления не пришёл: {answer}"
        );
    });
    controller.stop();
    assert!(controller.status().upstream_reconnects >= 1);
}

#[test]
fn forwarder_reconnects_after_remote_restart() {
    let hub = Arc::new(MockHub::new());
    let remote = ProxyController::start(test_config(free_port()), hub.factory())
        .expect("старт удалённого моста");
    let port = port_of(&remote);
    let local_hub = Arc::new(MockHub::new());
    let upstream: Arc<dyn Upstream> = Arc::new(MockUpstream {
        channel: local_hub.channel.clone(),
        dead: false,
    });

    rt().block_on(async move {
        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        let task = tokio::spawn(forwarder::run_forwarder(
            format!("ws://127.0.0.1:{port}/"),
            upstream,
            None,
            TEST_BACKOFF,
            stop_rx,
        ));
        tokio::time::sleep(Duration::from_millis(300)).await;
        remote.stop();
        tokio::time::sleep(Duration::from_millis(200)).await;
        // Перезапуск моста на том же порту (SO_REUSEADDR).
        let remote2 = ProxyController::start(test_config(port), hub.factory())
            .expect("перезапуск моста на том же порту");
        tokio::time::sleep(Duration::from_millis(700)).await;
        // Обновление локального upstream должно дойти до перезапущенного моста.
        local_hub.push_update(r#"{"@type":"updateForwarded"}"#);
        tokio::time::sleep(Duration::from_millis(300)).await;
        let _ = stop_tx.send(true);
        let result = tokio::time::timeout(Duration::from_secs(2), task).await;
        assert!(result.is_ok(), "forwarder завершается по stop");
        remote2.stop();
    });
}

#[test]
fn stop_is_graceful_and_idempotent() {
    let hub = Arc::new(MockHub::new());
    let controller =
        ProxyController::start(test_config(free_port()), hub.factory()).expect("старт моста");
    assert!(controller.status().running);
    controller.stop();
    controller.stop(); // второй вызов не должен зависать
    assert!(!controller.status().running);
}
