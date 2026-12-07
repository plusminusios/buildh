//! Настройки, темы и встроенный tg-ws-proxy — UniFFI-слой.
//!
//! `AppSettings` — Configuration Manager поверх `rustgram-config`
//! (валидация, миграции, бэкапы, восстановление). Темы Material You /
//! NothingUI / Liquid Morph отдаются как данные. `WsProxyBridge` управляет
//! WebSocket-мостом к TDLib JSON (`tg-ws-proxy`).

use rustgram_config::themes::{ThemeDefinition, ThemeRegistry};
use rustgram_config::{
    AppConfig, AppearanceSettings, ConfigManager, DarkMode, LogLevel, NetworkSettings,
    PerformanceSettings, ThemeId,
};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

// ---------------------------------------------------------------------------
// UI-типы (плоские, для Swift)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum UiThemeId {
    MaterialYou,
    NothingUi,
    LiquidMorph,
}

impl From<ThemeId> for UiThemeId {
    fn from(value: ThemeId) -> Self {
        match value {
            ThemeId::MaterialYou => Self::MaterialYou,
            ThemeId::NothingUi => Self::NothingUi,
            ThemeId::LiquidMorph => Self::LiquidMorph,
        }
    }
}

impl From<UiThemeId> for ThemeId {
    fn from(value: UiThemeId) -> Self {
        match value {
            UiThemeId::MaterialYou => Self::MaterialYou,
            UiThemeId::NothingUi => Self::NothingUi,
            UiThemeId::LiquidMorph => Self::LiquidMorph,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum UiDarkMode {
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum UiLogLevel {
    Info,
    Error,
    Warn,
    Debug,
    Trace,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct UiAppearanceSettings {
    pub theme: UiThemeId,
    pub dark_mode: UiDarkMode,
    /// RGB-цвет акцента; None — акцент темы.
    pub accent_override: Option<u32>,
    /// Радиус углов (pt); None — значение темы.
    pub corner_radius_override: Option<f64>,
    /// Интенсивность акцента 0.0–1.0 (Material You: насыщенность).
    pub accent_intensity: f64,
    pub animations: bool,
    pub transparency: bool,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct UiPerformanceSettings {
    pub log_level: UiLogLevel,
    pub cache_max_messages_per_chat: u32,
    pub plugin_step_budget: u32,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct UiNetworkSettings {
    pub ws_proxy_enabled: bool,
    pub ws_proxy_bind: String,
    pub ws_proxy_heartbeat_secs: u32,
    pub ws_proxy_max_sessions: u32,
    pub ws_proxy_auth_token: String,
}

/// Полное определение темы для отрисовки в SwiftUI.
#[derive(Clone, Debug, uniffi::Record)]
pub struct UiThemeDefinition {
    pub id: String,
    pub name: String,
    pub accent_light: u32,
    pub canvas_light: u32,
    pub surface_light: u32,
    pub tone_light: u32,
    pub on_accent_light: u32,
    pub accent_dark: u32,
    pub canvas_dark: u32,
    pub surface_dark: u32,
    pub tone_dark: u32,
    pub on_accent_dark: u32,
    pub corner_radius: f64,
    /// "default" | "rounded" | "monospaced"
    pub typography: String,
    pub animation_response: f64,
    pub animation_damping: f64,
    pub dot_grid: bool,
    pub glass: bool,
    pub morph_shapes: bool,
}

impl From<&ThemeDefinition> for UiThemeDefinition {
    fn from(theme: &ThemeDefinition) -> Self {
        Self {
            id: theme.id.clone(),
            name: theme.name.clone(),
            accent_light: theme.light.accent,
            canvas_light: theme.light.canvas,
            surface_light: theme.light.surface,
            tone_light: theme.light.tone,
            on_accent_light: theme.light.on_accent,
            accent_dark: theme.dark.accent,
            canvas_dark: theme.dark.canvas,
            surface_dark: theme.dark.surface,
            tone_dark: theme.dark.tone,
            on_accent_dark: theme.dark.on_accent,
            corner_radius: theme.corner_radius,
            typography: match theme.typography {
                rustgram_config::Typography::Default => "default".to_string(),
                rustgram_config::Typography::Rounded => "rounded".to_string(),
                rustgram_config::Typography::Monospaced => "monospaced".to_string(),
            },
            animation_response: theme.animation_response,
            animation_damping: theme.animation_damping,
            dot_grid: theme.dot_grid,
            glass: theme.glass,
            morph_shapes: theme.morph_shapes,
        }
    }
}

/// Снимок состояния tg-ws-proxy.
#[derive(Clone, Debug, Default, uniffi::Record)]
pub struct UiWsProxyStatus {
    pub running: bool,
    pub bind: String,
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
// AppSettings — Configuration Manager
// ---------------------------------------------------------------------------

/// Единая точка настроек приложения: файл `app-config.json` в `config_dir`,
/// темы — встроенные + переопределения из `config_dir/themes/*.json`.
#[derive(uniffi::Object)]
pub struct AppSettings {
    manager: ConfigManager,
    themes_dir: PathBuf,
    state: Mutex<AppConfig>,
}

#[uniffi::export]
impl AppSettings {
    /// Загружает (или создаёт) конфиг; битые файлы восстанавливает.
    #[uniffi::constructor]
    pub fn new(config_dir: String) -> Arc<Self> {
        let dir = PathBuf::from(&config_dir);
        let manager = ConfigManager::new(dir.join("app-config.json"));
        let fallback = || {
            (
                AppConfig::fresh(),
                rustgram_config::LoadReport {
                    migrations: Vec::new(),
                    validation_fixes: Vec::new(),
                    recovered_from: None,
                },
            )
        };
        let (config, report) = manager.load().unwrap_or_else(|_| fallback());
        // Нормализованный конфиг сохраняется, если пришлось что-то чинить
        // или файла ещё не было.
        if report.recovered_from.is_some()
            || !report.validation_fixes.is_empty()
            || !report.migrations.is_empty()
            || !manager.path().exists()
        {
            let _ = manager.save(&config);
        }
        Arc::new(Self {
            manager,
            themes_dir: dir.join("themes"),
            state: Mutex::new(config),
        })
    }

    pub fn appearance(&self) -> UiAppearanceSettings {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        ui_appearance(&state.appearance)
    }

    pub fn set_appearance(&self, value: UiAppearanceSettings) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.appearance = AppearanceSettings {
            theme: value.theme.into(),
            dark_mode: match value.dark_mode {
                UiDarkMode::System => DarkMode::System,
                UiDarkMode::Light => DarkMode::Light,
                UiDarkMode::Dark => DarkMode::Dark,
            },
            accent_override: value.accent_override,
            corner_radius_override: value.corner_radius_override,
            accent_intensity: value.accent_intensity.clamp(0.0, 1.0),
            animations: value.animations,
            transparency: value.transparency,
        };
        let snapshot = state.clone();
        drop(state);
        let _ = self.manager.save(&snapshot);
    }

    pub fn performance(&self) -> UiPerformanceSettings {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        UiPerformanceSettings {
            log_level: match state.performance.log_level {
                LogLevel::Info => UiLogLevel::Info,
                LogLevel::Error => UiLogLevel::Error,
                LogLevel::Warn => UiLogLevel::Warn,
                LogLevel::Debug => UiLogLevel::Debug,
                LogLevel::Trace => UiLogLevel::Trace,
            },
            cache_max_messages_per_chat: state.performance.cache_max_messages_per_chat,
            plugin_step_budget: state.performance.plugin_step_budget,
        }
    }

    pub fn set_performance(&self, value: UiPerformanceSettings) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.performance = PerformanceSettings {
            log_level: match value.log_level {
                UiLogLevel::Info => LogLevel::Info,
                UiLogLevel::Error => LogLevel::Error,
                UiLogLevel::Warn => LogLevel::Warn,
                UiLogLevel::Debug => LogLevel::Debug,
                UiLogLevel::Trace => LogLevel::Trace,
            },
            cache_max_messages_per_chat: value.cache_max_messages_per_chat.clamp(50, 5000),
            plugin_step_budget: value.plugin_step_budget.clamp(100_000, 50_000_000),
        };
        let snapshot = state.clone();
        drop(state);
        let _ = self.manager.save(&snapshot);
    }

    pub fn network(&self) -> UiNetworkSettings {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        UiNetworkSettings {
            ws_proxy_enabled: state.network.ws_proxy_enabled,
            ws_proxy_bind: state.network.ws_proxy_bind.clone(),
            ws_proxy_heartbeat_secs: state.network.ws_proxy_heartbeat_secs,
            ws_proxy_max_sessions: state.network.ws_proxy_max_sessions,
            ws_proxy_auth_token: state.network.ws_proxy_auth_token.clone(),
        }
    }

    pub fn set_network(&self, value: UiNetworkSettings) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.network = NetworkSettings {
            ws_proxy_enabled: value.ws_proxy_enabled,
            ws_proxy_bind: value.ws_proxy_bind,
            ws_proxy_heartbeat_secs: value.ws_proxy_heartbeat_secs.clamp(5, 300),
            ws_proxy_max_sessions: value.ws_proxy_max_sessions.clamp(1, 16),
            ws_proxy_auth_token: value.ws_proxy_auth_token,
        };
        let snapshot = state.clone();
        drop(state);
        let _ = self.manager.save(&snapshot);
    }

    /// Все темы (встроенные + валидные переопределения из config_dir/themes).
    pub fn themes(&self) -> Vec<UiThemeDefinition> {
        ThemeRegistry::load(&self.themes_dir)
            .all()
            .into_iter()
            .map(UiThemeDefinition::from)
            .collect()
    }

    /// Одна тема по id ("material-you" | "nothing-ui" | "liquid-morph").
    pub fn theme(&self, id: String) -> Option<UiThemeDefinition> {
        ThemeRegistry::load(&self.themes_dir)
            .get(&id)
            .map(UiThemeDefinition::from)
    }

    /// Текущая тема (с учётом настроек).
    pub fn current_theme(&self) -> UiThemeDefinition {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let id = state.appearance.theme.as_str().to_string();
        drop(state);
        self.theme(id)
            .or_else(|| {
                ThemeRegistry::with_builtins()
                    .get("liquid-morph")
                    .map(UiThemeDefinition::from)
            })
            .expect("встроенная тема liquid-morph всегда доступна")
    }

    /// Тон-палитра Material You от seed-акцента (аппроксимация Material).
    pub fn material_tonal_palette(&self, seed_rgb: u32) -> Vec<u32> {
        rustgram_config::themes::material_tonal_palette(seed_rgb).to_vec()
    }

    /// Применить интенсивность акцента к цвету (0.0–1.0).
    pub fn apply_accent_intensity(&self, color: u32, intensity: f64) -> u32 {
        rustgram_config::themes::apply_accent_intensity(color, intensity)
    }

    /// Полный конфиг в JSON (экран «Разработчик»).
    pub fn export_config(&self) -> String {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.to_json().unwrap_or_else(|_| "{}".to_string())
    }

    /// Импорт конфига из JSON. None — успех, Some(ошибка) — нет.
    pub fn import_config(&self, json: String) -> Option<String> {
        match self.manager.import(&json) {
            Ok(config) => {
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                *state = config;
                None
            }
            Err(error) => Some(error.to_string()),
        }
    }

    /// Путь к файлу конфига (для экрана «Разработчик»).
    pub fn config_path(&self) -> String {
        self.manager.path().display().to_string()
    }

    /// Версия схемы конфига.
    pub fn schema_version(&self) -> u32 {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .schema_version
    }
}

fn ui_appearance(value: &AppearanceSettings) -> UiAppearanceSettings {
    UiAppearanceSettings {
        theme: value.theme.into(),
        dark_mode: match value.dark_mode {
            DarkMode::System => UiDarkMode::System,
            DarkMode::Light => UiDarkMode::Light,
            DarkMode::Dark => UiDarkMode::Dark,
        },
        accent_override: value.accent_override,
        corner_radius_override: value.corner_radius_override,
        accent_intensity: value.accent_intensity,
        animations: value.animations,
        transparency: value.transparency,
    }
}

// ---------------------------------------------------------------------------
// WsProxyBridge — встроенный tg-ws-proxy
// ---------------------------------------------------------------------------

/// Управление WebSocket-мостом к выделенному инстансу TDLib.
///
/// Мост поднимает собственный TDLib-клиент (отдельная сессия и база —
/// параметры задаются первым запросом `setTdlibParameters` со стороны
/// WebSocket-клиента). Это не туннель в UI-сессию приложения.
#[derive(uniffi::Object)]
pub struct WsProxyBridge {
    controller: Mutex<Option<Arc<tg_ws_proxy::ProxyController>>>,
}

#[uniffi::export]
impl WsProxyBridge {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            controller: Mutex::new(None),
        })
    }

    /// Запустить мост. None — успех; Some(ошибка) — нет.
    pub fn start(
        &self,
        bind: String,
        heartbeat_secs: u32,
        max_sessions: u32,
        auth_token: String,
    ) -> Option<String> {
        let mut slot = self.controller.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = slot.as_ref()
            && existing.status().running
        {
            return Some(format!("мост уже запущен на {}", existing.bind_addr()));
        }
        let config = tg_ws_proxy::WsProxyConfig {
            bind,
            max_sessions: max_sessions.clamp(1, 16) as usize,
            heartbeat_interval: Duration::from_secs(heartbeat_secs.clamp(5, 300) as u64),
            heartbeat_timeout: Duration::from_secs(10),
            max_frame_bytes: 1024 * 1024,
            session_queue: 256,
            auth_token: if auth_token.trim().is_empty() {
                None
            } else {
                Some(auth_token)
            },
            reconnect: tg_ws_proxy::BackoffPolicy::default(),
        };
        #[cfg(feature = "tdlib-ffi")]
        let factory: tg_ws_proxy::UpstreamFactory =
            Arc::new(|| tg_ws_proxy::upstream::TdlibUpstream::new().map(|u| u as _));
        #[cfg(not(feature = "tdlib-ffi"))]
        let factory: tg_ws_proxy::UpstreamFactory = Arc::new(|| {
            Err("мост требует libtdjson: пересоберите ядро с фичей tdlib-ffi".to_string())
        });
        match tg_ws_proxy::ProxyController::start(config, factory) {
            Ok(controller) => {
                *slot = Some(controller);
                None
            }
            Err(error) => Some(error),
        }
    }

    /// Остановить мост (graceful).
    pub fn stop(&self) {
        if let Some(controller) = self
            .controller
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            controller.stop();
        }
    }

    /// Текущее состояние моста.
    pub fn status(&self) -> UiWsProxyStatus {
        let slot = self.controller.lock().unwrap_or_else(|e| e.into_inner());
        match slot.as_ref() {
            Some(controller) => {
                let status = controller.status();
                UiWsProxyStatus {
                    running: status.running,
                    bind: controller.bind_addr().to_string(),
                    uptime_secs: status.uptime_secs,
                    sessions_total: status.sessions_total,
                    sessions_active: status.sessions_active,
                    requests_in: status.requests_in,
                    responses_out: status.responses_out,
                    updates_broadcast: status.updates_broadcast,
                    errors: status.errors,
                    upstream_reconnects: status.upstream_reconnects,
                    last_error: status.last_error,
                }
            }
            None => UiWsProxyStatus::default(),
        }
    }
}
