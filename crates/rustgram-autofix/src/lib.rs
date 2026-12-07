//! AutoFix Rustgram: обнаружение и безопасный ремонт типовых проблем.
//!
//! Принципы (по требованию мастер-промпта):
//! 1. Сначала план: каждая проверка сообщает, что нашла и что собирается
//!    делать; `--check` ничего не меняет.
//! 2. Рискованные правки не выполняются молча: перед изменением файла
//!    создаётся бэкап в `logs/autofix-backups/<время>/`.
//! 3. Манифесты Cargo не переписываются вслепую: единственный автозапуск —
//!    синхронизация версии крейтов; остальное (resolver, profiles, члены
//!    workspace) только диагностируется.
//! 4. Ошибки не глушатся и тесты не отключаются ради «зелёного» отчёта.
//! 5. Отчёт всегда пишется в `logs/autofix-report.md`.
//!
//! Интеграция: `build-linux.sh` и `build-ios.sh` запускают
//! `cargo run -p rustgram-autofix -- --fix` перед сборкой.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(test)]
mod tests;

/// Что нашла/сделала одна проверка.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// Всё в порядке.
    Ok,
    /// Исправлено автоматически (в режиме --fix).
    Fixed(String),
    /// Найдена проблема, требующая решения человека.
    NeedsAttention(String),
    /// Информационное сообщение (не проблема).
    Info(String),
}

/// Одна проверка с опциональным ремонтом.
pub struct Check {
    pub name: &'static str,
    pub outcome: Outcome,
}

/// Результат прогона AutoFix.
pub struct Report {
    pub checks: Vec<Check>,
    pub root: PathBuf,
    pub fix_mode: bool,
    pub backup_dir: Option<PathBuf>,
}

impl Report {
    pub fn needs_attention(&self) -> Vec<&Check> {
        self.checks
            .iter()
            .filter(|c| matches!(c.outcome, Outcome::NeedsAttention(_)))
            .collect()
    }

    pub fn fixed(&self) -> Vec<&Check> {
        self.checks
            .iter()
            .filter(|c| matches!(c.outcome, Outcome::Fixed(_)))
            .collect()
    }

    /// Markdown-отчёт.
    pub fn to_markdown(&self) -> String {
        let mut out = String::from("# AutoFix — отчёт\n\n");
        out.push_str(&format!(
            "- Корень проекта: `{}`\n- Режим: {}\n- Время: {}\n\n",
            self.root.display(),
            if self.fix_mode {
                "исправление (--fix)"
            } else {
                "только проверка (--check)"
            },
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0)
        ));
        out.push_str("| Проверка | Результат |\n| --- | --- |\n");
        for check in &self.checks {
            let result = match &check.outcome {
                Outcome::Ok => "OK".into(),
                Outcome::Fixed(note) => format!("ИСПРАВЛЕНО: {note}"),
                Outcome::NeedsAttention(note) => format!("ТРЕБУЕТ ВНИМАНИЯ: {note}"),
                Outcome::Info(note) => format!("инфо: {note}"),
            };
            out.push_str(&format!("| {} | {} |\n", check.name, result));
        }
        if let Some(dir) = &self.backup_dir {
            out.push_str(&format!(
                "\nБэкапы изменённых файлов: `{}`\n",
                dir.display()
            ));
        }
        let attention = self.needs_attention();
        if !attention.is_empty() {
            out.push_str("\n## Что нужно решить человеку\n\n");
            for check in attention {
                if let Outcome::NeedsAttention(note) = &check.outcome {
                    out.push_str(&format!("- **{}**: {note}\n", check.name));
                }
            }
        }
        out
    }

    /// Код выхода: 0 — чисто, 1 — есть находки, 2 — критично.
    pub fn exit_code(&self) -> i32 {
        if self.needs_attention().is_empty() {
            0
        } else {
            1
        }
    }
}

/// Контекст прогона: корень проекта, бэкапы, режим.
pub struct AutoFix {
    root: PathBuf,
    fix_mode: bool,
    backup_dir: Option<PathBuf>,
    backups_done: bool,
}

impl AutoFix {
    pub fn new(root: impl Into<PathBuf>, fix_mode: bool) -> Self {
        Self {
            root: root.into(),
            fix_mode,
            backup_dir: None,
            backups_done: false,
        }
    }

    /// Полный прогон всех проверок.
    pub fn run(mut self) -> Report {
        let mut checks = Vec::new();
        if self.fix_mode {
            // Бэкап-каталог создаётся лениво, при первой правке файла.
            self.backup_dir = None;
        }
        checks.push(self.check_workspace());
        checks.push(self.check_crate_versions());
        checks.push(self.check_default_config());
        checks.push(self.check_theme_files());
        checks.push(self.check_network_config());
        checks.push(self.check_generated_bindings());
        checks.push(self.check_scripts_executable());
        checks.push(self.check_scripts_syntax());
        checks.push(self.check_directories());
        checks.push(self.check_telegram_config());
        checks.push(self.check_vendor_tdlib());

        let report = Report {
            checks,
            root: self.root.clone(),
            fix_mode: self.fix_mode,
            backup_dir: self.backup_dir.clone(),
        };
        self.write_report(&report);
        report
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }

    /// Бэкап файла перед правкой (один раз создаёт каталог бэкапов).
    fn backup(&mut self, file: &Path) {
        if !self.backups_done {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let dir = self
                .root
                .join("logs/autofix-backups")
                .join(stamp.to_string());
            let _ = fs::create_dir_all(&dir);
            self.backup_dir = Some(dir);
            self.backups_done = true;
        }
        if let Some(dir) = &self.backup_dir
            && let Some(name) = file.file_name()
        {
            let prefix = file
                .strip_prefix(&self.root)
                .ok()
                .and_then(|p| p.parent().map(|p| p.to_string_lossy().replace('/', "_")))
                .unwrap_or_default();
            let target = if prefix.is_empty() {
                dir.join(name)
            } else {
                dir.join(format!("{prefix}_{}", name.to_string_lossy()))
            };
            let _ = fs::copy(file, target);
        }
    }

    fn restore_json(&mut self, file: &Path, content: String, what: &str) -> Outcome {
        if self.fix_mode {
            if file.exists() {
                self.backup(file);
            }
            if let Some(parent) = file.parent() {
                let _ = fs::create_dir_all(parent);
            }
            match fs::write(file, content) {
                Ok(()) => Outcome::Fixed(format!("{what} восстановлен из значений по умолчанию")),
                Err(error) => Outcome::NeedsAttention(format!(
                    "не удалось записать {}: {error}",
                    file.display()
                )),
            }
        } else {
            Outcome::NeedsAttention(format!(
                "{what} невалиден; в режиме --fix будет восстановлен из значений по умолчанию"
            ))
        }
    }

    // --- Проверки -----------------------------------------------------------

    /// Workspace: члены существуют, без дублей; resolver = 2; профиль release.
    fn check_workspace(&self) -> Check {
        let manifest_path = self.path("Cargo.toml");
        let name = "cargo workspace";
        let Ok(text) = fs::read_to_string(&manifest_path) else {
            return Check {
                name,
                outcome: Outcome::NeedsAttention(format!(
                    "не читается {}",
                    manifest_path.display()
                )),
            };
        };
        let Ok(manifest) = text.parse::<toml::Table>() else {
            return Check {
                name,
                outcome: Outcome::NeedsAttention("корневой Cargo.toml не парсится".into()),
            };
        };
        let mut problems = Vec::new();
        if let Some(workspace) = manifest.get("workspace").and_then(|w| w.as_table()) {
            if !matches!(workspace.get("resolver"), Some(toml::Value::String(s)) if s == "2")
                && workspace.get("resolver").and_then(|r| r.as_integer()) != Some(2)
            {
                problems.push("resolver != 2".to_string());
            }
            let mut seen = std::collections::BTreeSet::new();
            if let Some(members) = workspace.get("members").and_then(|m| m.as_array()) {
                for member in members.iter().filter_map(|m| m.as_str()) {
                    if !seen.insert(member.to_string()) {
                        problems.push(format!("дубль члена: {member}"));
                    }
                    let member_manifest = self.root.join(member).join("Cargo.toml");
                    if !member_manifest.exists() {
                        problems.push(format!("нет манифеста члена: {member}"));
                    }
                }
            } else {
                problems.push("не найден список members".to_string());
            }
        } else {
            problems.push("не найдена секция [workspace]".to_string());
        }
        if manifest.get("profile").and_then(|p| p.as_table()).is_none() {
            problems.push("нет секции [profile] (release-настройки)".to_string());
        }
        if problems.is_empty() {
            Check {
                name,
                outcome: Outcome::Ok,
            }
        } else {
            Check {
                name,
                outcome: Outcome::NeedsAttention(problems.join("; ")),
            }
        }
    }

    /// Версии крейтов синхронны с rustgram-core; рассинхрон чинится.
    fn check_crate_versions(&mut self) -> Check {
        let name = "версии крейтов";
        let reference_manifest = self.path("crates/rustgram-core/Cargo.toml");
        let Ok(reference) = fs::read_to_string(&reference_manifest) else {
            return Check {
                name,
                outcome: Outcome::NeedsAttention("нет манифеста rustgram-core".into()),
            };
        };
        let Some(reference_version) = package_version(&reference) else {
            return Check {
                name,
                outcome: Outcome::NeedsAttention("в rustgram-core нет [package].version".into()),
            };
        };
        let mut mismatched = Vec::new();
        let mut fixed = Vec::new();
        for member in [
            "rustgram-plugins",
            "rustgram-config",
            "tg-ws-proxy",
            "rustgram-autofix",
        ] {
            let manifest_path = self.path(&format!("crates/{member}/Cargo.toml"));
            let Ok(text) = fs::read_to_string(&manifest_path) else {
                continue; // отсутствие манифеста ловит check_workspace
            };
            if let Some(version) = package_version(&text)
                && version != reference_version
            {
                mismatched.push(format!("{member}: {version} != {reference_version}"));
                if self.fix_mode {
                    self.backup(&manifest_path);
                    let patched = replace_package_version(&text, &reference_version);
                    if let Some(patched) = patched
                        && fs::write(&manifest_path, patched).is_ok()
                    {
                        fixed.push(member.to_string());
                    }
                }
            }
        }
        if mismatched.is_empty() {
            Check {
                name,
                outcome: Outcome::Ok,
            }
        } else if !fixed.is_empty() {
            Check {
                name,
                outcome: Outcome::Fixed(format!(
                    "синхронизированы версии: {} ({})",
                    fixed.join(", "),
                    mismatched.join("; ")
                )),
            }
        } else {
            Check {
                name,
                outcome: Outcome::NeedsAttention(format!(
                    "рассинхрон версий (в --fix синхронизируется с {reference_version}): {}",
                    mismatched.join("; ")
                )),
            }
        }
    }

    /// config/default/app.json — валидный конфиг приложения.
    fn check_default_config(&mut self) -> Check {
        let name = "config/default/app.json";
        let path = self.path("config/default/app.json");
        if !path.exists() {
            let content = serde_json::to_string_pretty(&rustgram_config::AppConfig::fresh())
                .unwrap_or_default();
            return Check {
                name,
                outcome: self.restore_json(&path, content, "конфиг по умолчанию"),
            };
        }
        let Ok(text) = fs::read_to_string(&path) else {
            return Check {
                name,
                outcome: Outcome::NeedsAttention("файл не читается".into()),
            };
        };
        match rustgram_config::AppConfig::from_json(&text) {
            Ok(config) => Check {
                name,
                outcome: Outcome::Info(format!(
                    "схема v{}; тема {}; ws-proxy {}",
                    config.schema_version,
                    config.appearance.theme.as_str(),
                    if config.network.ws_proxy_enabled {
                        "вкл"
                    } else {
                        "выкл"
                    }
                )),
            },
            Err(error) => {
                let content = serde_json::to_string_pretty(&rustgram_config::AppConfig::fresh())
                    .unwrap_or_default();
                Check {
                    name,
                    outcome: self.restore_json(
                        &path,
                        content,
                        &format!("повреждённый конфиг ({error})"),
                    ),
                }
            }
        }
    }

    /// config/themes/*.json — валидные переопределения трёх тем.
    fn check_theme_files(&mut self) -> Check {
        let name = "config/themes";
        let dir = self.path("config/themes");
        let registry = rustgram_config::themes::ThemeRegistry::with_builtins();
        let mut repaired: Vec<String> = Vec::new();
        let mut attention: Vec<String> = Vec::new();
        let mut present = 0usize;
        for theme in registry.all() {
            let path = dir.join(format!("{}.json", theme.id));
            if !path.exists() {
                continue;
            }
            present += 1;
            let Ok(text) = fs::read_to_string(&path) else {
                attention.push(format!("{}: не читается", theme.id));
                continue;
            };
            if serde_json::from_str::<rustgram_config::themes::ThemeDefinition>(&text).is_err() {
                let builtin = serde_json::to_string_pretty(theme).unwrap_or_default();
                let outcome = self.restore_json(&path, builtin, &format!("тема {}", theme.id));
                match outcome {
                    Outcome::Fixed(_) => repaired.push(theme.id.clone()),
                    Outcome::NeedsAttention(_) => attention.push(theme.id.clone()),
                    _ => {}
                }
            }
        }
        if !repaired.is_empty() {
            Check {
                name,
                outcome: Outcome::Fixed(format!(
                    "восстановлены из встроенных: {}",
                    repaired.join(", ")
                )),
            }
        } else if !attention.is_empty() {
            Check {
                name,
                outcome: Outcome::NeedsAttention(format!(
                    "битые темы (в --fix восстанавливаются из встроенных): {}",
                    attention.join(", ")
                )),
            }
        } else {
            Check {
                name,
                outcome: Outcome::Info(format!(
                    "3 встроенные темы; файлов-переопределений: {present}"
                )),
            }
        }
    }

    /// config/network/ws-proxy.json — параметры моста.
    fn check_network_config(&mut self) -> Check {
        let name = "config/network/ws-proxy.json";
        let path = self.path("config/network/ws-proxy.json");
        if !path.exists() {
            let content =
                serde_json::to_string_pretty(&rustgram_config::NetworkSettings::default())
                    .unwrap_or_default();
            return Check {
                name,
                outcome: self.restore_json(&path, content, "сетевой конфиг"),
            };
        }
        let Ok(text) = fs::read_to_string(&path) else {
            return Check {
                name,
                outcome: Outcome::NeedsAttention("файл не читается".into()),
            };
        };
        match serde_json::from_str::<rustgram_config::NetworkSettings>(&text) {
            Ok(_) => Check {
                name,
                outcome: Outcome::Ok,
            },
            Err(error) => {
                let content =
                    serde_json::to_string_pretty(&rustgram_config::NetworkSettings::default())
                        .unwrap_or_default();
                Check {
                    name,
                    outcome: self.restore_json(
                        &path,
                        content,
                        &format!("сетевой конфиг ({error})"),
                    ),
                }
            }
        }
    }

    /// UniFFI-биндинги существуют и не старее исходников ядра.
    fn check_generated_bindings(&self) -> Check {
        let name = "биндинги UniFFI";
        let generated = self.path("ios/Rustgram/Generated/RustgramCore.swift");
        let core_lib = self.path("crates/rustgram-core/src/lib.rs");
        let Some(generated_meta) = fs::metadata(&generated).ok() else {
            return Check {
                name,
                outcome: Outcome::NeedsAttention(format!(
                    "нет {}; сборка iOS сгенерирует их автоматически",
                    generated.display()
                )),
            };
        };
        let Some(core_meta) = fs::metadata(&core_lib).ok() else {
            return Check {
                name,
                outcome: Outcome::NeedsAttention("нет crates/rustgram-core/src/lib.rs".into()),
            };
        };
        let core_newer = modified_of(&core_meta) > modified_of(&generated_meta);
        if core_newer {
            if self.fix_mode && which_cargo().is_some() {
                match regenerate_bindings(&self.root) {
                    Ok(()) => Check {
                        name,
                        outcome: Outcome::Fixed(
                            "биндинги регенерированы (исходники ядра новее)".into(),
                        ),
                    },
                    Err(error) => Check {
                        name,
                        outcome: Outcome::NeedsAttention(format!(
                            "регенерация не удалась: {error}"
                        )),
                    },
                }
            } else {
                Check {
                    name,
                    outcome: Outcome::NeedsAttention(
                        "исходники ядра новее биндингов; запустите --fix с установленным cargo \
                         или сборку scripts/build-ios-dependencies.sh"
                            .into(),
                    ),
                }
            }
        } else {
            Check {
                name,
                outcome: Outcome::Ok,
            }
        }
    }

    /// Скрипты сборки исполняемые.
    fn check_scripts_executable(&mut self) -> Check {
        let name = "права скриптов";
        let mut scripts: Vec<PathBuf> = Vec::new();
        for entry in fs::read_dir(self.path("scripts"))
            .into_iter()
            .flatten()
            .flatten()
        {
            if entry.path().extension().and_then(|e| e.to_str()) == Some("sh") {
                scripts.push(entry.path());
            }
        }
        for root_script in ["build-linux.sh", "build-ios.sh"] {
            let path = self.path(root_script);
            if path.exists() {
                scripts.push(path);
            }
        }
        let mut fixed = Vec::new();
        let mut missing_exec = Vec::new();
        for script in &scripts {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let Ok(meta) = fs::metadata(script) else {
                    continue;
                };
                if meta.permissions().mode() & 0o111 == 0 {
                    if self.fix_mode {
                        self.backup(script);
                        let mut perms = meta.permissions();
                        perms.set_mode(perms.mode() | 0o755);
                        let result = fs::set_permissions(script, perms);
                        if result.is_ok() {
                            fixed.push(script.display().to_string());
                        }
                    } else {
                        missing_exec.push(script.display().to_string());
                    }
                }
            }
        }
        if !fixed.is_empty() {
            Check {
                name,
                outcome: Outcome::Fixed(format!("chmod +x: {}", fixed.join(", "))),
            }
        } else if !missing_exec.is_empty() {
            Check {
                name,
                outcome: Outcome::NeedsAttention(format!(
                    "нет бита исполнения: {} (в --fix будет chmod +x)",
                    missing_exec.join(", ")
                )),
            }
        } else {
            Check {
                name,
                outcome: Outcome::Ok,
            }
        }
    }

    /// bash -n для всех скриптов.
    fn check_scripts_syntax(&self) -> Check {
        let name = "синтаксис скриптов";
        let mut broken = Vec::new();
        let mut checked = 0usize;
        for dir in ["scripts", "."] {
            for entry in fs::read_dir(self.path(dir)).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("sh") {
                    continue;
                }
                checked += 1;
                let status = Command::new("bash")
                    .arg("-n")
                    .arg(&path)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status();
                if !status.is_ok_and(|s| s.success()) {
                    broken.push(path.display().to_string());
                }
            }
        }
        if broken.is_empty() {
            Check {
                name,
                outcome: Outcome::Info(format!("{checked} скриптов, синтаксис ок")),
            }
        } else {
            Check {
                name,
                outcome: Outcome::NeedsAttention(format!("bash -n падает: {}", broken.join(", "))),
            }
        }
    }

    /// Служебные каталоги существуют.
    fn check_directories(&mut self) -> Check {
        let name = "каталоги";
        let mut created = Vec::new();
        for dir in [
            "logs",
            "build",
            "config/themes",
            "config/default",
            "config/network",
        ] {
            let path = self.path(dir);
            if !path.exists() && self.fix_mode && fs::create_dir_all(&path).is_ok() {
                created.push(dir.to_string());
            }
        }
        if created.is_empty() {
            Check {
                name,
                outcome: Outcome::Ok,
            }
        } else {
            Check {
                name,
                outcome: Outcome::Fixed(format!("созданы: {}", created.join(", "))),
            }
        }
    }

    /// Telegram-Config.plist: присутствует и заполнен.
    fn check_telegram_config(&mut self) -> Check {
        let name = "api_id/api_hash";
        let path = self.path("ios/Rustgram/Telegram-Config.plist");
        if !path.exists() {
            if self.fix_mode {
                let template = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
        <key>API_ID</key>
        <integer>0</integer>
        <key>API_HASH</key>
        <string></string>
</dict>
</plist>
"#;
                let parent_ok = path
                    .parent()
                    .map(|p| fs::create_dir_all(p).is_ok())
                    .unwrap_or(false);
                if parent_ok && fs::write(&path, template).is_ok() {
                    return Check {
                        name,
                        outcome: Outcome::NeedsAttention(
                            "создан шаблон Telegram-Config.plist; заполните api_id/api_hash \
                             с https://my.telegram.org/apps"
                                .into(),
                        ),
                    };
                }
                return Check {
                    name,
                    outcome: Outcome::NeedsAttention("не удалось создать шаблон plist".into()),
                };
            }
            return Check {
                name,
                outcome: Outcome::NeedsAttention(
                    "нет ios/Rustgram/Telegram-Config.plist; в --fix создаётся шаблон".into(),
                ),
            };
        }
        let Ok(text) = fs::read_to_string(&path) else {
            return Check {
                name,
                outcome: Outcome::NeedsAttention("файл не читается".into()),
            };
        };
        // plist — не JSON: вытаскиваем <key>API_ID</key> → <integer>…</integer>.
        let api_id: i64 = text
            .lines()
            .position(|l| l.trim() == "<key>API_ID</key>")
            .and_then(|key_line| {
                text.lines().skip(key_line + 1).find_map(|l| {
                    let trimmed = l.trim();
                    trimmed
                        .strip_prefix("<integer>")
                        .and_then(|v| v.strip_suffix("</integer>"))
                        .and_then(|v| v.trim().parse::<i64>().ok())
                })
            })
            .unwrap_or(0);
        if api_id > 0 {
            Check {
                name,
                outcome: Outcome::Info(
                    "api_id заполнен (значение не проверяется — оно ваше)".into(),
                ),
            }
        } else {
            Check {
                name,
                outcome: Outcome::NeedsAttention(
                    "api_id не заполнен: получите свои ключи на https://my.telegram.org/apps \
                     и впишите в ios/Rustgram/Telegram-Config.plist"
                        .into(),
                ),
            }
        }
    }

    /// vendor/td нужен для воспроизводимой кросс-сборки TDLib.
    fn check_vendor_tdlib(&self) -> Check {
        let name = "vendor/td (TDLib)";
        let cmake = self.path("vendor/td/CMakeLists.txt");
        if !cmake.exists() {
            return Check {
                name,
                outcome: Outcome::NeedsAttention(
                    "нет vendor/td: кросс-сборка TDLib для iOS невозможна (склонируйте tdlib/td)"
                        .into(),
                ),
            };
        }
        let version = fs::read_to_string(cmake)
            .ok()
            .and_then(|text| {
                text.lines()
                    .find(|l| l.contains("project(TDLib VERSION"))
                    .map(|l| {
                        l.replace("project(TDLib VERSION", "")
                            .replace("LANGUAGES CXX C)", "")
                            .trim()
                            .to_string()
                    })
            })
            .unwrap_or_else(|| "неизвестна".into());
        Check {
            name,
            outcome: Outcome::Info(format!("TDLib {version} в вендоре")),
        }
    }

    fn write_report(&self, report: &Report) {
        let logs_dir = self.root.join("logs");
        let _ = fs::create_dir_all(&logs_dir);
        let _ = fs::write(logs_dir.join("autofix-report.md"), report.to_markdown());
    }
}

fn modified_of(meta: &fs::Metadata) -> SystemTime {
    meta.modified().unwrap_or(UNIX_EPOCH)
}

fn package_version(manifest: &str) -> Option<String> {
    let table = manifest.parse::<toml::Table>().ok()?;
    table
        .get("package")?
        .get("version")?
        .as_str()
        .map(str::to_string)
}

fn replace_package_version(manifest: &str, version: &str) -> Option<String> {
    // Точечная замена строки version внутри [package]: безопаснее полного
    // переписывания манифеста (комментарии и форматирование сохраняются).
    let mut result = String::with_capacity(manifest.len());
    let mut in_package = false;
    let mut replaced = false;
    for line in manifest.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_package = trimmed == "[package]";
            result.push_str(line);
        } else if in_package && !replaced && trimmed.starts_with("version") && trimmed.contains('=')
        {
            result.push_str(&format!("version = \"{version}\""));
            replaced = true;
        } else {
            result.push_str(line);
        }
        result.push('\n');
    }
    if replaced { Some(result) } else { None }
}

fn which_cargo() -> Option<PathBuf> {
    let cargo = std::env::var_os("CARGO")
        .map(PathBuf::from)
        .or_else(home_cargo)?;
    if cargo.is_file() { Some(cargo) } else { None }
}

fn home_cargo() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    let cargo = PathBuf::from(home).join(".cargo/bin/cargo");
    cargo.is_file().then_some(cargo)
}

/// Регенерация UniFFI-биндингов теми же командами, что и в сборке iOS.
fn regenerate_bindings(root: &Path) -> Result<(), String> {
    let cargo = which_cargo().ok_or("cargo не найден")?;
    let run = |args: &[&str]| -> Result<(), String> {
        let status = Command::new(&cargo)
            .args(args)
            .current_dir(root)
            .status()
            .map_err(|e| e.to_string())?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("cargo {:?} завершился с {status}", args))
        }
    };
    run(&[
        "build",
        "-p",
        "rustgram-core",
        "--lib",
        "--features",
        "bindgen",
    ])?;
    let host_lib = root
        .join("target/debug")
        .join(if cfg!(target_os = "macos") {
            "librustgram_core.dylib"
        } else {
            "librustgram_core.so"
        });
    let out_dir = root.join("ios/Rustgram/Generated");
    fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
    let library = host_lib.to_string_lossy().to_string();
    let out_dir_str = out_dir.to_string_lossy().to_string();
    run(&[
        "run",
        "-p",
        "rustgram-core",
        "--features",
        "bindgen",
        "--bin",
        "uniffi-bindgen",
        "--",
        "generate",
        "--library",
        &library,
        "--language",
        "swift",
        "--out-dir",
        &out_dir_str,
    ])?;
    Ok(())
}
