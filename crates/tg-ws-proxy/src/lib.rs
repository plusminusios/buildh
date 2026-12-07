//! tg-ws-proxy — WebSocket-мост к TDLib JSON API.
//!
//! Назначение (определено по факту: компонента в проекте ранее не было):
//! локальный WebSocket-эндпоинт, за которым скрывается **выделенный инстанс
//! TDLib** (своя сессия, своя база — отдельная от сессии UI-приложения).
//! Инструменты и твики на устройстве (RootHide) могут говорить полным
//! TDLib JSON API по `ws://127.0.0.1:8085/`, не встраивая TDLib в себя.
//!
//! Что это НЕ является:
//! - не MTProto-протокол (MTProto целиком остаётся внутри TDLib);
//! - не туннель в UI-сессию приложения;
//! - не заявка на совместимость с официальным API Telegram сверх того,
//!   что даёт сама TDLib.
//!
//! Возможности: мультиплексирование запросов через `@extra`, broadcast
//! обновлений всем сессиям, heartbeat ping/pong с таймаутом, лимиты
//! (сессии/кадры/очереди), авторизация токеном, graceful shutdown,
//! статистика, автоматическое восстановление upstream с экспоненциальным
//! backoff и защитой от бесконечных реконнектов, режим клиента
//! (`forwarder`) с реконнектом к удалённому мосту.

pub mod forwarder;
pub mod server;
#[cfg(feature = "tdlib-ffi")]
pub mod upstream;

#[cfg(test)]
mod tests;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

/// Тип upstream: фабрика создаёт новое соединение к TDLib при старте и
/// при каждом восстановлении после сбоя.
pub type UpstreamFactory = Arc<dyn Fn() -> Result<Arc<dyn Upstream>, String> + Send + Sync>;

/// Ответы TDLib доставляются через broadcast-канал: один экземпляр на
/// подписчика (роутер сервера или forwarder).
pub type UpstreamReceiver = tokio::sync::broadcast::Receiver<String>;

/// Источник сообщений TDLib (реальный клиент или мок для тестов).
pub trait Upstream: Send + Sync {
    /// Отправить запрос в TDLib.
    fn send(&self, request: &str) -> Result<(), String>;
    /// Подписаться на поток ответов и обновлений.
    fn subscribe(&self) -> Result<UpstreamReceiver, String>;
}

// ---------------------------------------------------------------------------
// Конфигурация
// ---------------------------------------------------------------------------

/// Политика экспоненциального backoff с джиттером.
#[derive(Clone, Debug)]
pub struct BackoffPolicy {
    pub initial: Duration,
    pub max: Duration,
    pub multiplier: f64,
    /// None — бесконечно; Some(n) — после n неудач сдаться.
    pub max_attempts: Option<u32>,
}

impl Default for BackoffPolicy {
    fn default() -> Self {
        Self {
            initial: Duration::from_millis(500),
            max: Duration::from_secs(30),
            multiplier: 2.0,
            max_attempts: Some(5),
        }
    }
}

impl BackoffPolicy {
    /// Следующая задержка с джиттером ±25%. `None` — попытки исчерпаны.
    pub fn delay(&self, attempt: u32) -> Option<Duration> {
        if let Some(max) = self.max_attempts
            && attempt >= max
        {
            return None;
        }
        let exp = self.multiplier.powi(attempt.min(31) as i32);
        let base = self.initial.as_secs_f64() * exp;
        let capped = base.min(self.max.as_secs_f64());
        // Джиттер 0.75..=1.25 без внешнего rand: xorshift от времени.
        let jitter = 0.75 + (jitter_seed() % 50) as f64 / 100.0;
        Some(Duration::from_secs_f64(capped * jitter))
    }
}

/// Детерминированный на один вызов источник джиттера (время + счётчик).
fn jitter_seed() -> u64 {
    use std::sync::atomic::AtomicU64 as Counter;
    static COUNTER: Counter = Counter::new(0x9E3779B97F4A7C15);
    let mix = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64 ^ d.as_secs())
        .unwrap_or(0);
    mix.wrapping_mul(0x2545F4914F6CDD1D)
        .wrapping_add(COUNTER.fetch_add(0x9E3779B97F4A7C15, Ordering::Relaxed))
        .rotate_left(17)
        | 1
}

/// Конфигурация прокси-сервера.
#[derive(Clone, Debug)]
pub struct WsProxyConfig {
    /// Адрес привязки. Для доступа только с устройства — 127.0.0.1.
    pub bind: String,
    pub max_sessions: usize,
    pub heartbeat_interval: Duration,
    /// Сколько ждать pong после ping, прежде чем разорвать соединение.
    pub heartbeat_timeout: Duration,
    /// Максимальный размер одного сообщения/кадра.
    pub max_frame_bytes: usize,
    /// Глубина исходящей очереди сессии; переполнение = медленный клиент,
    /// сессия закрывается (backpressure без.unbind памяти).
    pub session_queue: usize,
    /// Токен доступа; None — без авторизации (только localhost).
    pub auth_token: Option<String>,
    /// Восстановление upstream после сбоя.
    pub reconnect: BackoffPolicy,
}

impl Default for WsProxyConfig {
    fn default() -> Self {
        Self {
            bind: "127.0.0.1:8085".to_string(),
            max_sessions: 4,
            heartbeat_interval: Duration::from_secs(30),
            heartbeat_timeout: Duration::from_secs(10),
            max_frame_bytes: 1024 * 1024,
            session_queue: 256,
            auth_token: None,
            reconnect: BackoffPolicy::default(),
        }
    }
}

// ---------------------------------------------------------------------------
// Статистика
// ---------------------------------------------------------------------------

/// Счётчики прокси (потокобезопасно, для UniFFI и экрана настроек).
#[derive(Debug, Default)]
pub struct WsProxyStats {
    pub sessions_total: AtomicU64,
    pub sessions_active: AtomicU64,
    pub requests_in: AtomicU64,
    pub responses_out: AtomicU64,
    pub updates_broadcast: AtomicU64,
    pub errors: AtomicU64,
    pub upstream_reconnects: AtomicU64,
    started_at: Mutex<Option<SystemTime>>,
    last_error: Mutex<Option<String>>,
}

impl WsProxyStats {
    pub fn snapshot(&self) -> WsProxyStatus {
        let running = self.started_at.lock().is_ok_and(|s| s.is_some());
        let uptime = self
            .started_at
            .lock()
            .ok()
            .and_then(|s| s.map(|started| started.elapsed().unwrap_or_default().as_secs()))
            .unwrap_or(0);
        WsProxyStatus {
            running,
            uptime_secs: uptime,
            sessions_total: self.sessions_total.load(Ordering::Relaxed),
            sessions_active: self.sessions_active.load(Ordering::Relaxed),
            requests_in: self.requests_in.load(Ordering::Relaxed),
            responses_out: self.responses_out.load(Ordering::Relaxed),
            updates_broadcast: self.updates_broadcast.load(Ordering::Relaxed),
            errors: self.errors.load(Ordering::Relaxed),
            upstream_reconnects: self.upstream_reconnects.load(Ordering::Relaxed),
            last_error: self
                .last_error
                .lock()
                .ok()
                .and_then(|e| e.clone())
                .unwrap_or_default(),
        }
    }

    fn start(&self) {
        if let Ok(mut started) = self.started_at.lock() {
            *started = Some(SystemTime::now());
        }
    }

    fn stop(&self) {
        if let Ok(mut started) = self.started_at.lock() {
            *started = None;
        }
    }

    fn set_error(&self, message: impl Into<String>) {
        if let Ok(mut slot) = self.last_error.lock() {
            *slot = Some(message.into());
        }
    }
}

/// Неизменяемый снимок состояния (пересекает FFI).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct WsProxyStatus {
    pub running: bool,
    pub uptime_secs: u64,
    pub sessions_total: u64,
    pub sessions_active: u64,
    pub requests_in: u64,
    pub responses_out: u64,
    pub updates_broadcast: u64,
    pub errors: u64,
    pub upstream_reconnects: u64,
    pub last_error: String,
}

// ---------------------------------------------------------------------------
// Контроллер (владелец tokio-рантайма)
// ---------------------------------------------------------------------------

/// Управление прокси: старт/стоп/статус из любого потока (например, из UniFFI).
pub struct ProxyController {
    stats: Arc<WsProxyStats>,
    bind: String,
    stop_tx: tokio::sync::watch::Sender<bool>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl ProxyController {
    /// Запускает сервер на выделенном потоке с собственным tokio-рантаймом.
    ///
    /// `factory` вызывается при старте и при каждом восстановлении upstream.
    pub fn start(config: WsProxyConfig, factory: UpstreamFactory) -> Result<Arc<Self>, String> {
        let stats = Arc::new(WsProxyStats::default());
        let config_bind = config.bind.clone();
        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        let thread_stats = Arc::clone(&stats);
        let handle = std::thread::Builder::new()
            .name("tg-ws-proxy".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                    .expect("tokio runtime для tg-ws-proxy");
                runtime.block_on(async move {
                    let serve_stats = Arc::clone(&thread_stats);
                    let result = server::serve(config, factory, serve_stats, stop_rx).await;
                    if let Err(error) = result {
                        thread_stats.set_error(error.clone());
                        thread_stats.errors.fetch_add(1, Ordering::Relaxed);
                    }
                    thread_stats.stop();
                });
            })
            .map_err(|e| format!("не запустить поток tg-ws-proxy: {e}"))?;
        // Дождаться фактического старта слушателя (или ошибки).
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            let status = stats.snapshot();
            if status.running || !status.last_error.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let status = stats.snapshot();
        if !status.running && !status.last_error.is_empty() {
            return Err(status.last_error);
        }
        if !status.running {
            return Err("tg-ws-proxy не стартовал за 5 секунд".to_string());
        }
        Ok(Arc::new(Self {
            stats,
            bind: config_bind,
            stop_tx,
            thread: Mutex::new(Some(handle)),
        }))
    }

    /// Адрес, на котором слушает сервер (для отображения в UI).
    pub fn bind_addr(&self) -> &str {
        &self.bind
    }

    pub fn status(&self) -> WsProxyStatus {
        self.stats.snapshot()
    }

    /// Graceful shutdown: остановить приём, закрыть сессии, дождаться потока.
    pub fn stop(&self) {
        let _ = self.stop_tx.send(true);
        if let Ok(mut slot) = self.thread.lock()
            && let Some(handle) = slot.take()
        {
            let _ = handle.join();
        }
    }
}

impl Drop for ProxyController {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod backoff_tests {
    use super::*;

    #[test]
    fn backoff_grows_caps_and_exhausts() {
        let policy = BackoffPolicy {
            initial: Duration::from_millis(100),
            max: Duration::from_millis(800),
            multiplier: 2.0,
            max_attempts: Some(4),
        };
        let mut prev = Duration::ZERO;
        for attempt in 0..3 {
            let delay = policy.delay(attempt).expect("попытка ещё допустима");
            assert!(delay >= prev, "задержки должны расти");
            assert!(
                delay.as_millis() <= 800 * 125 / 100,
                "не выше cap с джиттером"
            );
            prev = delay;
        }
        assert!(policy.delay(4).is_none(), "после max_attempts — None");
    }

    #[test]
    fn backoff_infinite_when_no_cap() {
        let policy = BackoffPolicy {
            max_attempts: None,
            ..BackoffPolicy::default()
        };
        assert!(policy.delay(1_000).is_some());
    }

    #[test]
    fn backoff_jitter_stays_in_bounds() {
        let policy = BackoffPolicy {
            initial: Duration::from_secs(1),
            max: Duration::from_secs(30),
            multiplier: 2.0,
            max_attempts: None,
        };
        for attempt in 0..10 {
            let delay = policy.delay(attempt).unwrap();
            let base = Duration::from_secs(1u64 << attempt.min(5)).min(Duration::from_secs(30));
            assert!(delay >= base.mul_f64(0.74), "ниже джиттера: {delay:?}");
            assert!(delay <= base.mul_f64(1.26), "выше джиттера: {delay:?}");
        }
    }
}
