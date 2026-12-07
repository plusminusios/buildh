//! Configuration Manager Rustgram.
//!
//! Единая точка управления настройками приложения: загрузка/сохранение с
//! атомарной записью, валидация с зажимом значений, версионированные миграции,
//! ротация бэкапов и восстановление после порчи файла. Темы (Material You,
//! NothingUI, Liquid Morph) описываются данными — см. [`themes`].

pub mod themes;

#[cfg(test)]
mod tests;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Текущая версия схемы конфига.
pub const SCHEMA_VERSION: u32 = 2;
/// Сколько бэкапов конфига храним.
pub const BACKUPS_KEEP: usize = 3;

#[derive(Debug)]
pub struct ConfigError(pub String);

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ConfigError {}

impl ConfigError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

pub type Result<T> = std::result::Result<T, ConfigError>;

// ---------------------------------------------------------------------------
// Разделы настроек
// ---------------------------------------------------------------------------

/// Тема оформления: одна из трёх систем.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThemeId {
    MaterialYou,
    NothingUi,
    LiquidMorph,
}

impl ThemeId {
    pub const ALL: [ThemeId; 3] = [Self::MaterialYou, Self::NothingUi, Self::LiquidMorph];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::MaterialYou => "material-you",
            Self::NothingUi => "nothing-ui",
            Self::LiquidMorph => "liquid-morph",
        }
    }
}

/// Режим тёмной темы.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DarkMode {
    #[default]
    System,
    Light,
    Dark,
}

/// Типографика темы.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Typography {
    #[default]
    Default,
    Rounded,
    Monospaced,
}

/// Уровень журналирования ядра.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LogLevel {
    #[default]
    Info,
    Error,
    Warn,
    Debug,
    Trace,
}

/// Внешний вид.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AppearanceSettings {
    pub theme: ThemeId,
    pub dark_mode: DarkMode,
    /// Переопределение акцента (RGB). None — акцент темы.
    pub accent_override: Option<u32>,
    /// Переопределение радиуса углов (pt). None — значение темы.
    pub corner_radius_override: Option<f64>,
    /// Интенсивность акцента 0.0–1.0 (Material You: насыщенность тон-палитры).
    pub accent_intensity: f64,
    /// Анимации нажатий и переходов.
    pub animations: bool,
    /// Стеклянные/полупрозрачные панели (Liquid Morph).
    pub transparency: bool,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            theme: ThemeId::LiquidMorph,
            dark_mode: DarkMode::System,
            accent_override: None,
            corner_radius_override: None,
            accent_intensity: 1.0,
            animations: true,
            transparency: true,
        }
    }
}

/// Производительность.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PerformanceSettings {
    pub log_level: LogLevel,
    /// Максимум сообщений в кеше на чат.
    pub cache_max_messages_per_chat: u32,
    /// Бюджет шагов интерпретатора плагинов на один вызов.
    pub plugin_step_budget: u32,
}

impl Default for PerformanceSettings {
    fn default() -> Self {
        Self {
            log_level: LogLevel::Info,
            cache_max_messages_per_chat: 400,
            plugin_step_budget: 4_000_000,
        }
    }
}

/// Сеть: встроенный tg-ws-proxy (WebSocket-мост к TDLib JSON).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct NetworkSettings {
    pub ws_proxy_enabled: bool,
    pub ws_proxy_bind: String,
    pub ws_proxy_heartbeat_secs: u32,
    pub ws_proxy_max_sessions: u32,
    /// Токен доступа; пустая строка — без авторизации (только localhost).
    pub ws_proxy_auth_token: String,
}

impl Default for NetworkSettings {
    fn default() -> Self {
        Self {
            ws_proxy_enabled: false,
            ws_proxy_bind: "127.0.0.1:8085".to_string(),
            ws_proxy_heartbeat_secs: 30,
            ws_proxy_max_sessions: 4,
            ws_proxy_auth_token: String::new(),
        }
    }
}

/// Настройки движка плагинов.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PluginsSettings {
    pub engine_enabled: bool,
}

/// Разработчик.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct DeveloperSettings {
    /// Подробные отладочные журналы (эквивалент log_level=debug).
    pub debug_logs: bool,
}

/// Корневой конфиг приложения.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub schema_version: u32,
    pub appearance: AppearanceSettings,
    pub performance: PerformanceSettings,
    pub network: NetworkSettings,
    pub plugins: PluginsSettings,
    pub developer: DeveloperSettings,
}

impl AppConfig {
    /// Конфиг по умолчанию с актуальной версией схемы.
    pub fn fresh() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            ..Self::default()
        }
    }

    /// Валидация с зажимом: возвращает список исправлений.
    pub fn validate(&mut self) -> Vec<String> {
        let mut fixes = Vec::new();
        if !ThemeId::ALL.contains(&self.appearance.theme) {
            fixes.push(format!(
                "appearance.theme: {:?} заменён на liquid-morph",
                self.appearance.theme
            ));
            self.appearance.theme = ThemeId::LiquidMorph;
        }
        if !(0.0..=1.0).contains(&self.appearance.accent_intensity) {
            fixes.push(format!(
                "appearance.accent_intensity {} зажат в 0.0..=1.0",
                self.appearance.accent_intensity
            ));
            self.appearance.accent_intensity = self.appearance.accent_intensity.clamp(0.0, 1.0);
        }
        if let Some(radius) = self.appearance.corner_radius_override
            && !(0.0..=36.0).contains(&radius)
        {
            fixes.push(format!(
                "appearance.corner_radius_override {} зажат в 0.0..=36.0",
                radius
            ));
            self.appearance.corner_radius_override = Some(radius.clamp(0.0, 36.0));
        }
        if let Some(accent) = self.appearance.accent_override
            && accent > 0xFFFFFF
        {
            fixes.push("appearance.accent_override: значение больше 0xFFFFFF обнулено".into());
            self.appearance.accent_override = None;
        }
        self.performance.cache_max_messages_per_chat =
            self.performance.cache_max_messages_per_chat.clamp(50, 5000);
        self.performance.plugin_step_budget = self
            .performance
            .plugin_step_budget
            .clamp(100_000, 50_000_000);
        let heartbeat = &mut self.network.ws_proxy_heartbeat_secs;
        if *heartbeat < 5 || *heartbeat > 300 {
            fixes.push(format!(
                "network.ws_proxy_heartbeat_secs {} зажат в 5..=300",
                *heartbeat
            ));
            *heartbeat = (*heartbeat).clamp(5, 300);
        }
        self.network.ws_proxy_max_sessions = self.network.ws_proxy_max_sessions.clamp(1, 16);
        if self.network.ws_proxy_bind.trim().is_empty() {
            fixes.push("network.ws_proxy_bind пуст — восстановлен 127.0.0.1:8085".into());
            self.network.ws_proxy_bind = "127.0.0.1:8085".into();
        }
        if self.network.ws_proxy_auth_token.len() > 256 {
            fixes.push("network.ws_proxy_auth_token длиннее 256 символов — обрезан".into());
            self.network.ws_proxy_auth_token.truncate(256);
        }
        fixes
    }

    /// Сериализация в pretty JSON.
    pub fn to_json(&self) -> Result<String> {
        serde_json::to_string_pretty(self).map_err(|e| ConfigError::new(e.to_string()))
    }

    /// Загрузка из JSON с миграциями. Валидацию вызывает [`ConfigManager::load`].
    pub fn from_json(json: &str) -> Result<Self> {
        let mut value: serde_json::Value = serde_json::from_str(json)
            .map_err(|e| ConfigError::new(format!("невалидный JSON: {e}")))?;
        migrate(&mut value)?;
        let mut config: AppConfig = serde_json::from_value(value)
            .map_err(|e| ConfigError::new(format!("не соответствует схеме: {e}")))?;
        config.schema_version = SCHEMA_VERSION;
        Ok(config)
    }

    /// Парсинг с возвратом применённых миграций (для отчёта загрузки).
    fn from_json_with_migrations(json: &str) -> Result<(Self, Vec<String>)> {
        let mut value: serde_json::Value = serde_json::from_str(json)
            .map_err(|e| ConfigError::new(format!("невалидный JSON: {e}")))?;
        let migrations = migrate(&mut value)?;
        let mut config: AppConfig = serde_json::from_value(value)
            .map_err(|e| ConfigError::new(format!("не соответствует схеме: {e}")))?;
        config.schema_version = SCHEMA_VERSION;
        Ok((config, migrations))
    }
}

// ---------------------------------------------------------------------------
// Миграции
// ---------------------------------------------------------------------------

/// Миграции между версиями схемы. Возвращает список применённых шагов.
pub fn migrate(value: &mut serde_json::Value) -> Result<Vec<String>> {
    let mut steps = Vec::new();
    let version = value
        .get("schema_version")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(1);
    if version == 1 {
        // v1: тема и glass хранились flat-ключами, интенсивности акцента не было.
        if let Some(theme) = value
            .get("theme")
            .and_then(|v| v.as_str())
            .map(str::to_string)
        {
            let mapped = match theme.as_str() {
                "dot" | "nothing-ui" => ThemeId::NothingUi.as_str(),
                "material3" | "material-you" => ThemeId::MaterialYou.as_str(),
                _ => ThemeId::LiquidMorph.as_str(),
            };
            if !value
                .as_object()
                .is_some_and(|o| o.contains_key("appearance"))
            {
                let object = value
                    .as_object_mut()
                    .ok_or_else(|| ConfigError::new("конфиг не является объектом"))?;
                object.insert("appearance".to_string(), serde_json::json!({}));
            }
            if let Some(obj) = value.get_mut("appearance").and_then(|a| a.as_object_mut()) {
                obj.insert("theme".into(), serde_json::json!(mapped));
                obj.insert("accent_intensity".into(), serde_json::json!(1.0));
            }
            steps.push(format!("v1→v2: theme \"{theme}\" → \"{mapped}\""));
        } else if !value
            .as_object()
            .is_some_and(|o| o.contains_key("appearance"))
        {
            value["appearance"] = serde_json::to_value(AppearanceSettings::default())
                .map_err(|e| ConfigError::new(e.to_string()))?;
            steps.push("v1→v2: создан раздел appearance".into());
        }
        value["schema_version"] = serde_json::json!(SCHEMA_VERSION);
        steps.push("v1→v2: schema_version = 2".into());
    } else if version > SCHEMA_VERSION as u64 {
        return Err(ConfigError::new(format!(
            "конфиг версии {version} новее поддерживаемой {SCHEMA_VERSION}"
        )));
    }
    Ok(steps)
}

// ---------------------------------------------------------------------------
// Персистентность
// ---------------------------------------------------------------------------

/// Итог загрузки: сам конфиг + что пришлось сделать.
#[derive(Debug)]
pub struct LoadReport {
    pub migrations: Vec<String>,
    pub validation_fixes: Vec<String>,
    /// Файл был повреждён и восстановлен из бэкапа или с нуля.
    pub recovered_from: Option<String>,
}

/// Менеджер конфигурации: владеет файлом и его бэкапами.
pub struct ConfigManager {
    path: PathBuf,
    backup_dir: PathBuf,
}

impl ConfigManager {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let backup_dir = path
            .parent()
            .map(|p| p.join("backups"))
            .unwrap_or_else(|| PathBuf::from("backups"));
        Self { path, backup_dir }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Загрузка: файл → бэкапы → значения по умолчанию. Порченный файл
    /// уходит в карантин, а не теряется.
    pub fn load(&self) -> Result<(AppConfig, LoadReport)> {
        match fs::read_to_string(&self.path) {
            Ok(text) => match AppConfig::from_json_with_migrations(&text) {
                Ok((mut config, migrations)) => {
                    let validation_fixes = config.validate();
                    Ok((
                        config,
                        LoadReport {
                            migrations,
                            validation_fixes,
                            recovered_from: None,
                        },
                    ))
                }
                Err(error) => {
                    let quarantine = self.quarantine(&error);
                    if let Some((config, report)) = self.load_latest_backup() {
                        return Ok((
                            config,
                            LoadReport {
                                recovered_from: Some(format!(
                                    "бэкап (повреждённый файл: {quarantine})"
                                )),
                                ..report
                            },
                        ));
                    }
                    Ok((
                        AppConfig::fresh(),
                        LoadReport {
                            migrations: Vec::new(),
                            validation_fixes: Vec::new(),
                            recovered_from: Some(format!(
                                "значения по умолчанию (повреждённый файл: {quarantine})"
                            )),
                        },
                    ))
                }
            },
            Err(_) => {
                if let Some((config, report)) = self.load_latest_backup() {
                    return Ok((
                        config,
                        LoadReport {
                            recovered_from: Some("бэкап (файл отсутствовал)".into()),
                            ..report
                        },
                    ));
                }
                Ok((
                    AppConfig::fresh(),
                    LoadReport {
                        migrations: Vec::new(),
                        validation_fixes: Vec::new(),
                        recovered_from: Some("значения по умолчанию (файл отсутствовал)".into()),
                    },
                ))
            }
        }
    }

    /// Атомарное сохранение: tmp + rename, ротация бэкапов.
    pub fn save(&self, config: &AppConfig) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| ConfigError::new(format!("не создать каталог конфига: {e}")))?;
        }
        self.rotate_backups()?;
        let json = config.to_json()?;
        let tmp = self.path.with_extension("tmp");
        fs::write(&tmp, json).map_err(|e| ConfigError::new(format!("запись tmp: {e}")))?;
        fs::rename(&tmp, &self.path)
            .map_err(|e| ConfigError::new(format!("переименование tmp: {e}")))?;
        Ok(())
    }

    /// Экспорт текущего конфига в JSON-строку (для экрана «Разработчик»).
    pub fn export(&self, config: &AppConfig) -> Result<String> {
        config.to_json()
    }

    /// Импорт конфига из JSON: валидация + сохранение.
    pub fn import(&self, json: &str) -> Result<AppConfig> {
        let mut config = AppConfig::from_json(json)?;
        config.validate();
        self.save(&config)?;
        Ok(config)
    }

    fn quarantine(&self, error: &ConfigError) -> String {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let name = format!(
            "{}.corrupt-{stamp}.json",
            self.path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("config")
        );
        let quarantine_path = self.backup_dir.join(name);
        let _ = fs::create_dir_all(&self.backup_dir);
        let _ = fs::copy(&self.path, &quarantine_path);
        format!("{} ({error})", quarantine_path.display())
    }

    fn rotate_backups(&self) -> Result<()> {
        if !self.path.exists() {
            return Ok(());
        }
        fs::create_dir_all(&self.backup_dir)
            .map_err(|e| ConfigError::new(format!("не создать каталог бэкапов: {e}")))?;
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let backup = self.backup_dir.join(format!("config-{stamp}.json"));
        fs::copy(&self.path, &backup).map_err(|e| ConfigError::new(format!("бэкап: {e}")))?;
        let mut backups: Vec<PathBuf> = fs::read_dir(&self.backup_dir)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| n.starts_with("config-") && n.ends_with(".json"))
                    })
                    .collect()
            })
            .unwrap_or_default();
        backups.sort();
        while backups.len() > BACKUPS_KEEP {
            let oldest = backups.remove(0);
            let _ = fs::remove_file(oldest);
        }
        Ok(())
    }

    fn load_latest_backup(&self) -> Option<(AppConfig, LoadReport)> {
        let mut backups: Vec<PathBuf> = fs::read_dir(&self.backup_dir)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("config-") && n.ends_with(".json"))
            })
            .collect();
        backups.sort();
        let latest = backups.pop()?;
        let text = fs::read_to_string(latest).ok()?;
        let config = AppConfig::from_json(&text).ok()?;
        Some((
            config,
            LoadReport {
                migrations: Vec::new(),
                validation_fixes: Vec::new(),
                recovered_from: None,
            },
        ))
    }
}

/// Парсит RGB-цвет из строки вида "#RRGGBB" или "RRGGBB".
pub fn parse_hex_color(value: &str) -> Option<u32> {
    let hex = value.trim().trim_start_matches('#');
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok()
}
