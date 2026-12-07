//! Абстракция над TDLib JSON API. Реальная реализация включается фичей
//! `tdlib-ffi`; в тестах используется scripted-транспорт.

#[cfg(feature = "tdlib-ffi")]
use std::ffi::{CStr, CString};
#[cfg(feature = "tdlib-ffi")]
use std::os::raw::{c_char, c_double, c_void};

/// Минимальный контракт, который SDK использует для общения с TDLib.
pub trait JsonTransport: Send + Sync + 'static {
    /// Отправить JSON-запрос. По спецификации TDLib можно вызывать из любого потока.
    fn send(&self, request: &str);
    /// Получить следующее обновление. Вызывается ровно из одного потока.
    /// Возвращает `None`, если таймаут истёк.
    fn receive(&self, timeout_seconds: f64) -> Option<String>;
    fn close(&self);
}

/// Обёртка над C API `td_json_client_*`. Компилируется только с фичей
/// `tdlib-ffi`, чтобы ядро можно было тестировать на машине без TDLib.
#[cfg(feature = "tdlib-ffi")]
pub struct TdlibTransport {
    client: std::sync::Mutex<Option<*mut c_void>>,
}

// TDLib сам синхронизирует send/receive;destroy вызывается один раз в `close`.
#[cfg(feature = "tdlib-ffi")]
unsafe impl Send for TdlibTransport {}
#[cfg(feature = "tdlib-ffi")]
unsafe impl Sync for TdlibTransport {}

#[cfg(feature = "tdlib-ffi")]
impl TdlibTransport {
    pub fn new() -> Self {
        // SAFETY: создаём новый клиент; указатель хранится в Mutex.
        let client = unsafe { td_json_client_create() };
        Self {
            client: std::sync::Mutex::new(Some(client)),
        }
    }

    fn with_client<T>(&self, f: impl FnOnce(*mut c_void) -> T) -> Option<T> {
        let guard = self.client.lock().ok()?;
        Some(f((*guard)?))
    }
}

#[cfg(feature = "tdlib-ffi")]
impl Default for TdlibTransport {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(feature = "tdlib-ffi")]
impl JsonTransport for TdlibTransport {
    fn send(&self, request: &str) {
        let request = CString::new(request).expect("TDLib request contains NUL byte");
        self.with_client(|client| unsafe { td_json_client_send(client, request.as_ptr()) });
    }

    fn receive(&self, timeout_seconds: f64) -> Option<String> {
        let ptr = self.with_client(|client| unsafe {
            td_json_client_receive(client, timeout_seconds as c_double)
        })?;
        if ptr.is_null() {
            return None;
        }
        // SAFETY: TDLib вернул валидную нуль-терминированную UTF-8 строку.
        Some(
            unsafe { CStr::from_ptr(ptr) }
                .to_string_lossy()
                .into_owned(),
        )
    }

    fn close(&self) {
        if let Some(client) = self.client.lock().ok().and_then(|mut guard| guard.take()) {
            unsafe { td_json_client_destroy(client) };
        }
    }
}

#[cfg(feature = "tdlib-ffi")]
impl Drop for TdlibTransport {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(feature = "tdlib-ffi")]
unsafe extern "C" {
    fn td_json_client_create() -> *mut c_void;
    fn td_json_client_send(client: *mut c_void, request: *const c_char);
    fn td_json_client_receive(client: *mut c_void, timeout: c_double) -> *const c_char;
    fn td_json_client_destroy(client: *mut c_void);
}
