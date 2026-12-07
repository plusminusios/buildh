//! Тесты AutoFix на временных каталогах: проверки находят проблемы,
//! ремонт восстанавливает файлы из значений по умолчанию, бэкапы создаются.

use crate::{AutoFix, Outcome};
use std::fs;
use std::path::PathBuf;

fn temp_project(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rustgram-autofix-test-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    // Минимальный скелет проекта.
    fs::create_dir_all(dir.join("crates/rustgram-core/src")).unwrap();
    fs::create_dir_all(dir.join("crates/rustgram-plugins/src")).unwrap();
    fs::create_dir_all(dir.join("scripts")).unwrap();
    fs::create_dir_all(dir.join("logs")).unwrap();
    fs::write(
        dir.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/rustgram-core\", \"crates/rustgram-plugins\"]\nresolver = \"2\"\n\n[profile.release]\nopt-level = 2\n",
    )
    .unwrap();
    fs::write(
        dir.join("crates/rustgram-core/Cargo.toml"),
        "[package]\nname = \"rustgram-core\"\nversion = \"1.3.0-b1\"\nedition = \"2024\"\n",
    )
    .unwrap();
    fs::write(
        dir.join("crates/rustgram-plugins/Cargo.toml"),
        "[package]\nname = \"rustgram-plugins\"\nversion = \"1.3.0-b1\"\nedition = \"2024\"\n",
    )
    .unwrap();
    fs::write(dir.join("crates/rustgram-core/src/lib.rs"), "// core\n").unwrap();
    dir
}

fn find<'a>(report: &'a crate::Report, name: &str) -> &'a crate::Check {
    report
        .checks
        .iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("нет проверки {name}"))
}

#[test]
fn check_mode_reports_broken_theme_but_does_not_touch_it() {
    let dir = temp_project("check-theme");
    fs::create_dir_all(dir.join("config/themes")).unwrap();
    fs::write(dir.join("config/themes/liquid-morph.json"), "{ не JSON").unwrap();

    let report = AutoFix::new(&dir, false).run();
    let theme = find(&report, "config/themes");
    assert!(matches!(theme.outcome, Outcome::NeedsAttention(ref t) if t.contains("liquid-morph")));
    // Файл не тронут в режиме --check.
    assert_eq!(
        fs::read_to_string(dir.join("config/themes/liquid-morph.json")).unwrap(),
        "{ не JSON"
    );
}

#[test]
fn fix_mode_restores_broken_theme_from_builtin() {
    let dir = temp_project("fix-theme");
    fs::create_dir_all(dir.join("config/themes")).unwrap();
    fs::write(dir.join("config/themes/liquid-morph.json"), "]]битый[[{").unwrap();

    let report = AutoFix::new(&dir, true).run();
    let theme = find(&report, "config/themes");
    assert!(matches!(theme.outcome, Outcome::Fixed(ref t) if t.contains("liquid-morph")));
    let restored: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(dir.join("config/themes/liquid-morph.json")).unwrap(),
    )
    .expect("восстановленный файл — валидный JSON");
    assert_eq!(restored["id"], "liquid-morph");
    // Бэкап повреждённого файла создан.
    assert!(
        dir.join("logs/autofix-backups").is_dir(),
        "бэкапы обязательны при правках"
    );
}

#[test]
fn fix_mode_creates_missing_default_and_network_configs() {
    let dir = temp_project("fix-configs");
    let report = AutoFix::new(&dir, true).run();
    assert!(dir.join("config/default/app.json").is_file());
    assert!(dir.join("config/network/ws-proxy.json").is_file());
    let app: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(dir.join("config/default/app.json")).unwrap())
            .unwrap();
    assert_eq!(app["schema_version"], 2);
    assert!(matches!(
        find(&report, "config/default/app.json").outcome,
        Outcome::Fixed(_)
    ));
}

#[test]
fn fix_mode_chmods_scripts() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp_project("chmod");
    let script = dir.join("scripts/build-ios-dependencies.sh");
    fs::write(&script, "#!/usr/bin/env bash\ntrue\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o644)).unwrap();

    let report = AutoFix::new(&dir, true).run();
    let perms = find(&report, "права скриптов");
    assert!(matches!(perms.outcome, Outcome::Fixed(_)));
    let mode = fs::metadata(&script).unwrap().permissions().mode();
    assert_ne!(mode & 0o111, 0, "скрипт должен стать исполняемым");
}

#[test]
fn version_mismatch_is_synced_by_fix() {
    let dir = temp_project("versions");
    fs::write(
        dir.join("crates/rustgram-plugins/Cargo.toml"),
        "[package]\nname = \"rustgram-plugins\"\nversion = \"0.9.9-old\"\nedition = \"2024\"\n",
    )
    .unwrap();
    let report = AutoFix::new(&dir, true).run();
    let versions = find(&report, "версии крейтов");
    assert!(matches!(versions.outcome, Outcome::Fixed(ref t) if t.contains("rustgram-plugins")));
    let text = fs::read_to_string(dir.join("crates/rustgram-plugins/Cargo.toml")).unwrap();
    assert!(text.contains("version = \"1.3.0-b1\""));
    assert!(
        text.contains("name = \"rustgram-plugins\""),
        "остальное сохранено"
    );
}

#[test]
fn missing_plist_becomes_template_and_zero_api_id_is_flagged() {
    let dir = temp_project("plist");
    let report = AutoFix::new(&dir, true).run();
    assert!(dir.join("ios/Rustgram/Telegram-Config.plist").is_file());
    let api = find(&report, "api_id/api_hash");
    assert!(
        matches!(api.outcome, Outcome::NeedsAttention(_)),
        "шаблон с API_ID=0 должен требовать заполнения: {:?}",
        api.outcome
    );
}

#[test]
fn broken_workspace_is_never_autorewritten() {
    let dir = temp_project("workspace");
    fs::write(
        dir.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/nope\"]\n",
    )
    .unwrap();
    let report = AutoFix::new(&dir, true).run();
    let workspace = find(&report, "cargo workspace");
    assert!(
        matches!(workspace.outcome, Outcome::NeedsAttention(ref t) if t.contains("crates/nope"))
    );
    // Манифест не переписан: правки workspace требуют человека.
    assert_eq!(
        fs::read_to_string(dir.join("Cargo.toml")).unwrap(),
        "[workspace]\nmembers = [\"crates/nope\"]\n"
    );
}

#[test]
fn report_markdown_contains_all_checks() {
    let dir = temp_project("report");
    let report = AutoFix::new(&dir, false).run();
    let markdown = report.to_markdown();
    for name in [
        "cargo workspace",
        "версии крейтов",
        "config/default/app.json",
        "config/themes",
        "config/network/ws-proxy.json",
        "биндинги UniFFI",
        "права скриптов",
        "синтаксис скриптов",
        "каталоги",
        "api_id/api_hash",
        "vendor/td (TDLib)",
    ] {
        assert!(markdown.contains(name), "в отчёте нет проверки {name}");
    }
}
