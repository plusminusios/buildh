//! Выделенный инстанс TDLib как upstream моста (фича `tdlib-ffi`).
//!
//! Каждая инстанция владеет **собственным** td_json_client: своя сессия и
//! своя база (каталог задаётся запросом `setTdlibParameters` со стороны
//! WebSocket-клиента — как в любом приложении на TDLib). Это отдельная
//! сессия, а не туннель в UI-сессию приложения.

use crate::{Upstream, UpstreamReceiver};
use std::ffi::{CStr, CString, c_char};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

unsafe extern "C" {
    fn td_json_client_create() -> *mut c_void;
    fn td_json_client_send(client: *mut c_void, request: *const c_char);
    fn td_json_client_receive(client: *mut c_void, timeout: f64) -> *mut c_char;
    fn td_json_client_destroy(client: *mut c_void);
    fn free(ptr: *mut c_void);
}

#[allow(non_camel_case_types)]
type c_void = std::ffi::c_void;

/// TDLib-клиент: send из любого потока, один поток чтения, broadcast
/// ответов подписчикам (роутеру сервера).
pub struct TdlibUpstream {
    client: AtomicPtr<c_void>,
    closed: Arc<AtomicBool>,
    sender: tokio::sync::broadcast::Sender<String>,
    reader: Mutex<Option<JoinHandle<()>>>,
}

impl TdlibUpstream {
    /// Создаёт новый TDLib-клиент и поток чтения ответов.
    pub fn new() -> Result<Arc<Self>, String> {
        let client = unsafe { td_json_client_create() };
        if client.is_null() {
            return Err("td_json_client_create вернул NULL".to_string());
        }
        let (sender, _) = tokio::sync::broadcast::channel(1024);
        let closed = Arc::new(AtomicBool::new(false));
        let reader_sender = sender.clone();
        let reader_closed = Arc::clone(&closed);
        let handle = std::thread::Builder::new()
            .name("tg-ws-proxy-tdlib".into())
            .spawn({
                struct SendPtr(*mut std::ffi::c_void);
                unsafe impl Send for SendPtr {}
                impl SendPtr { fn as_ptr(&self) -> *mut std::ffi::c_void { self.0 } }
                let client_ptr = SendPtr(client);
                move || {
                    let client = client_ptr.as_ptr();
                loop {
                    // Короткий таймаут: поток замечает остановку за ≤0.5 с.
                    if reader_closed.load(Ordering::Acquire) {
                        break;
                    }
                    let response = unsafe { td_json_client_receive(client, 0.5) };
                    if response.is_null() {
                        continue;
                    }
                    let text = unsafe { CStr::from_ptr(response) }
                        .to_string_lossy()
                        .into_owned();
                    unsafe { free(response as *mut c_void) };
                    // Нет подписчиков — сообщение теряется; состояние можно
                    // перезапросить, обновления не критичны для моста.
                    let _ = reader_sender.send(text);
                }
            }})
            .map_err(|e| format!("не запустить поток чтения TDLib: {e}"))?;
        Ok(Arc::new(Self {
            client: AtomicPtr::new(client),
            closed,
            sender,
            reader: Mutex::new(Some(handle)),
        }))
    }
}

impl Upstream for TdlibUpstream {
    fn send(&self, request: &str) -> Result<(), String> {
        if self.closed.load(Ordering::Acquire) {
            return Err("TDLib-клиент закрыт".to_string());
        }
        let client = self.client.load(Ordering::Acquire);
        if client.is_null() {
            return Err("TDLib-клиент не создан".to_string());
        }
        let Ok(cstring) = CString::new(request) else {
            return Err("запрос содержит NUL-байт".to_string());
        };
        unsafe { td_json_client_send(client, cstring.as_ptr()) };
        Ok(())
    }

    fn subscribe(&self) -> Result<UpstreamReceiver, String> {
        if self.closed.load(Ordering::Acquire) {
            return Err("TDLib-клиент закрыт".to_string());
        }
        Ok(self.sender.subscribe())
    }
}

impl Drop for TdlibUpstream {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
        if let Ok(mut slot) = self.reader.lock() {
            if let Some(handle) = slot.take() {
                let _ = handle.join();
            }
        }
        let client = self.client.swap(ptr::null_mut(), Ordering::AcqRel);
        if !client.is_null() {
            unsafe { td_json_client_destroy(client) };
        }
    }
}
