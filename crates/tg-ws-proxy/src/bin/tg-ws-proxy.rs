//! Автономный бинарник tg-ws-proxy.
//!
//! serve   — WebSocket-мост к локальному TDLib (требуется фича tdlib-ffi).
//! connect — исходящее подключение к удалённому мосту с реконнектом.

#[cfg(feature = "tdlib-ffi")]
use tg_ws_proxy::upstream::TdlibUpstream;
#[cfg(feature = "tdlib-ffi")]
use tg_ws_proxy::{BackoffPolicy, WsProxyConfig};

#[allow(dead_code)]
fn usage() -> ! {
    eprintln!(
        "tg-ws-proxy 1.3.0-b1 — WebSocket-мост к TDLib JSON API\n\n\
         Использование:\n  \
         tg-ws-proxy serve [--bind 127.0.0.1:8085] [--token SECRET]\n  \
         tg-ws-proxy connect --url ws://host:port [--token SECRET]\n\n\
         serve поднимает локальный мост к выделенному инстансу TDLib;\n\
         connect подключается к удалённому мосту и прокачивает локальную TDLib.\n\
         WebSocket — транспорт для TDLib JSON; MTProto остаётся внутри TDLib."
    );
    std::process::exit(2);
}

#[cfg(feature = "tdlib-ffi")]
fn arg_value(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

#[cfg(not(feature = "tdlib-ffi"))]
fn main() {
    eprintln!(
        "tg-ws-proxy собран без фичи tdlib-ffi: режимы serve/connect недоступны.\n\
         Пересоберите: cargo build -p tg-ws-proxy --features tdlib-ffi"
    );
    std::process::exit(1);
}

#[cfg(feature = "tdlib-ffi")]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("serve") => serve(&args[1..]),
        Some("connect") => connect(&args[1..]),
        _ => usage(),
    }
}

#[cfg(not(feature = "tdlib-ffi"))]
#[allow(dead_code)]
fn serve(_args: &[String]) {
    eprintln!(
        "serve требует TDLib: пересоберите с --features tdlib-ffi\n\
         (без фичи крейт собирается для тестов без libtdjson)"
    );
    std::process::exit(1);
}

#[cfg(feature = "tdlib-ffi")]
fn serve(args: &[String]) {
    let mut config = WsProxyConfig {
        bind: arg_value(args, "--bind").unwrap_or_else(|| "127.0.0.1:8085".into()),
        auth_token: arg_value(args, "--token"),
        ..WsProxyConfig::default()
    };
    config.reconnect = BackoffPolicy::default();
    let controller = tg_ws_proxy::ProxyController::start(config, || TdlibUpstream::new())
        .unwrap_or_else(|e| {
            eprintln!("не запустить мост: {e}");
            std::process::exit(1);
        });
    println!(
        "мост слушает {} — Ctrl+C для остановки",
        controller.bind_addr()
    );
    // Ожидание Ctrl+C: процесс завершится по сигналу, а Drop контроллера
    // сделает graceful shutdown.
    loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
        let status = controller.status();
        if !status.running {
            eprintln!("мост остановлен: {}", status.last_error);
            std::process::exit(1);
        }
    }
}

#[cfg(not(feature = "tdlib-ffi"))]
#[allow(dead_code)]
fn connect(_args: &[String]) {
    eprintln!("connect требует TDLib: пересоберите с --features tdlib-ffi");
    std::process::exit(1);
}

#[cfg(feature = "tdlib-ffi")]
fn connect(args: &[String]) {
    let Some(url) = arg_value(args, "--url") else {
        usage();
    };
    let token = arg_value(args, "--token");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    let result = runtime.block_on(tg_ws_proxy::forwarder::run_forwarder(
        url.clone(),
        TdlibUpstream::new().unwrap_or_else(|e| panic!("TDLib: {e}")),
        token,
        BackoffPolicy::default(),
        stop_rx,
    ));
    let _ = stop_tx;
    match result {
        Ok(()) => println!("forwarder остановлен"),
        Err(error) => {
            eprintln!("forwarder: {error}");
            std::process::exit(1);
        }
    }
}
