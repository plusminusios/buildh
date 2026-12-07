//! Тесты Configuration Manager: валидация, миграции, бэкапы, восстановление,
//! темы.

use crate::themes::{ThemeDefinition, ThemeRegistry};
use crate::{AppConfig, ConfigManager, NetworkSettings, SCHEMA_VERSION, ThemeId};
use std::fs;

fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rustgram-config-test-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn defaults_are_valid_and_versioned() {
    let mut config = AppConfig::fresh();
    assert_eq!(config.schema_version, SCHEMA_VERSION);
    assert!(config.validate().is_empty());
    assert_eq!(config.appearance.theme, ThemeId::LiquidMorph);
    assert!(!config.network.ws_proxy_enabled);
}

#[test]
fn validation_clamps_out_of_range_values() {
    let mut config = AppConfig::fresh();
    config.network.ws_proxy_heartbeat_secs = 0;
    config.network.ws_proxy_max_sessions = 99;
    config.appearance.accent_intensity = 5.0;
    config.performance.plugin_step_budget = 1;
    let fixes = config.validate();
    assert!(!fixes.is_empty(), "должны быть исправления");
    assert_eq!(config.network.ws_proxy_heartbeat_secs, 5);
    assert_eq!(config.network.ws_proxy_max_sessions, 16);
    assert_eq!(config.appearance.accent_intensity, 1.0);
    assert_eq!(config.performance.plugin_step_budget, 100_000);
}

#[test]
fn migration_v1_flat_theme_to_v2() {
    let mut value = serde_json::json!({"theme": "dot"});
    let steps = crate::migrate(&mut value).unwrap();
    assert!(!steps.is_empty());
    assert_eq!(value["schema_version"], SCHEMA_VERSION);
    assert_eq!(value["appearance"]["theme"], "nothing-ui");
    assert_eq!(value["appearance"]["accent_intensity"], 1.0);

    let mut legacy_material = serde_json::json!({"theme": "material3"});
    crate::migrate(&mut legacy_material).unwrap();
    assert_eq!(legacy_material["appearance"]["theme"], "material-you");
}

#[test]
fn future_schema_version_is_rejected_not_silently_downgraded() {
    let error = AppConfig::from_json(r#"{"schema_version": 99}"#);
    assert!(error.is_err(), "конфиг из будущего должен отвергаться");
}

#[test]
fn save_and_load_roundtrip_preserves_settings() {
    let dir = temp_dir("roundtrip");
    let manager = ConfigManager::new(dir.join("config.json"));
    let mut config = AppConfig::fresh();
    config.network.ws_proxy_enabled = true;
    config.network.ws_proxy_bind = "127.0.0.1:9911".into();
    config.appearance.theme = ThemeId::NothingUi;
    manager.save(&config).unwrap();

    let (loaded, report) = manager.load().unwrap();
    assert_eq!(loaded, config);
    assert!(report.recovered_from.is_none());
    assert!(
        !dir.join("backups").is_dir() || fs::read_dir(dir.join("backups")).unwrap().count() >= 1
    );
}

#[test]
fn corrupted_config_recovers_from_backup() {
    let dir = temp_dir("corrupt");
    let manager = ConfigManager::new(dir.join("config.json"));
    let mut config = AppConfig::fresh();
    config.network.ws_proxy_bind = "127.0.0.1:7712".into();
    manager.save(&config).unwrap();
    // Второе сохранение: ротация создаёт бэкап предыдущей версии.
    let mut updated = config.clone();
    updated.network.ws_proxy_bind = "127.0.0.1:7713".into();
    std::thread::sleep(std::time::Duration::from_millis(20));
    manager.save(&updated).unwrap();

    // Порча файла после успешного бэкапа.
    fs::write(dir.join("config.json"), "{ не JSON совсем").unwrap();
    let (recovered, report) = manager.load().unwrap();
    assert_eq!(recovered.network.ws_proxy_bind, "127.0.0.1:7712");
    assert!(
        report
            .recovered_from
            .as_deref()
            .is_some_and(|r| r.contains("бэкап"))
    );
}

#[test]
fn corrupted_config_without_backup_falls_back_to_defaults() {
    let dir = temp_dir("corrupt-no-backup");
    let manager = ConfigManager::new(dir.join("config.json"));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("config.json"), "]]не json[[{").unwrap();

    let (recovered, report) = manager.load().unwrap();
    assert_eq!(recovered, AppConfig::fresh());
    assert!(
        report
            .recovered_from
            .as_deref()
            .is_some_and(|r| r.contains("по умолчанию"))
    );
}

#[test]
fn backups_rotate_and_keep_only_recent() {
    let dir = temp_dir("rotation");
    let manager = ConfigManager::new(dir.join("config.json"));
    for round in 0..6 {
        let mut config = AppConfig::fresh();
        config.appearance.accent_intensity = 0.1 * round as f64;
        std::thread::sleep(std::time::Duration::from_millis(15));
        manager.save(&config).unwrap();
    }
    let backups: Vec<_> = fs::read_dir(dir.join("backups"))
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.file_name()
                .to_str()
                .is_some_and(|n| n.starts_with("config-"))
        })
        .collect();
    assert!(
        backups.len() <= crate::BACKUPS_KEEP,
        "ротация сломана: {} бэкапов",
        backups.len()
    );
}

#[test]
fn import_validates_and_persists() {
    let dir = temp_dir("import");
    let manager = ConfigManager::new(dir.join("config.json"));
    let json = serde_json::json!({
        "schema_version": 2,
        "network": {"ws_proxy_bind": "0.0.0.0:9999", "ws_proxy_heartbeat_secs": 999}
    })
    .to_string();
    let imported = manager.import(&json).unwrap();
    assert_eq!(imported.network.ws_proxy_bind, "0.0.0.0:9999");
    assert_eq!(
        imported.network.ws_proxy_heartbeat_secs, 300,
        "зажим при импорте"
    );
    let (loaded, _) = manager.load().unwrap();
    assert_eq!(loaded.network.ws_proxy_bind, "0.0.0.0:9999");
}

#[test]
fn network_defaults_match_documented_values() {
    let network = NetworkSettings::default();
    assert_eq!(network.ws_proxy_bind, "127.0.0.1:8085");
    assert_eq!(network.ws_proxy_heartbeat_secs, 30);
    assert_eq!(network.ws_proxy_max_sessions, 4);
}

// --- Темы -----------------------------------------------------------------

#[test]
fn registry_has_three_named_themes() {
    let registry = ThemeRegistry::with_builtins();
    assert_eq!(registry.all().len(), 3);
    let material = registry.get("material-you").expect("material-you есть");
    let nothing = registry.get("nothing-ui").expect("nothing-ui есть");
    let liquid = registry.get("liquid-morph").expect("liquid-morph есть");
    assert_eq!(material.name, "Material You");
    assert!(material.light.tone != material.light.canvas);
    // NothingUI: монохромный фон и точечная сетка.
    assert!(nothing.dot_grid);
    assert!(!nothing.glass);
    // Liquid Morph: стекло и морфинг форм.
    assert!(liquid.glass && liquid.morph_shapes);
    assert!(!liquid.dot_grid);
}

#[test]
fn theme_light_canvas_is_light_and_dark_canvas_is_dark() {
    let registry = ThemeRegistry::with_builtins();
    for theme in registry.all() {
        assert!(
            theme.light.canvas >> 16 > 0x80,
            "{}: light canvas слишком тёмный",
            theme.id
        );
        assert!(
            theme.dark.canvas >> 16 < 0x80,
            "{}: dark canvas слишком светлый",
            theme.id
        );
        assert!(
            theme.light.accent != theme.dark.accent,
            "{}: акценты совпали",
            theme.id
        );
    }
}

#[test]
fn theme_overrides_load_and_invalid_fall_back() {
    let dir = temp_dir("themes");
    fs::create_dir_all(dir.join("themes")).unwrap();
    // Валидное переопределение: сериализуем полное определение темы.
    let mut custom = ThemeRegistry::with_builtins()
        .get("nothing-ui")
        .unwrap()
        .clone();
    custom.name = "NothingUI Custom".into();
    custom.corner_radius = 9.0;
    fs::write(
        dir.join("themes/nothing-ui.json"),
        serde_json::to_string_pretty(&custom).unwrap(),
    )
    .unwrap();
    // Битое переопределение.
    fs::write(dir.join("themes/liquid-morph.json"), "not json at all").unwrap();
    // Неизвестный id.
    let mut alien = custom.clone();
    alien.id = "whatever".into();
    fs::write(
        dir.join("themes/unknown.json"),
        serde_json::to_string(&alien).unwrap(),
    )
    .unwrap();

    let registry = ThemeRegistry::load(dir.join("themes"));
    assert_eq!(registry.all().len(), 3, "лишних тем появиться не должно");
    assert_eq!(registry.get("nothing-ui").unwrap().name, "NothingUI Custom");
    assert_eq!(registry.get("nothing-ui").unwrap().corner_radius, 9.0);
    assert_eq!(
        registry.get("liquid-morph").unwrap().name,
        "Liquid Morph",
        "битый файл откатился"
    );
    assert_eq!(
        registry.warnings.len(),
        2,
        "жалобы: битый JSON + неизвестный id"
    );
}

#[test]
fn theme_json_schema_roundtrip() {
    let registry = ThemeRegistry::with_builtins();
    let theme = registry.get("material-you").unwrap();
    let json = serde_json::to_string_pretty(theme).unwrap();
    let parsed: ThemeDefinition = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed, *theme);
}
