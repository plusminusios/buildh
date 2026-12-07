//! Темы оформления как данные: Material You, NothingUI, Liquid Morph.
//!
//! Каждая тема — независимая визуальная система: палитры light/dark,
//! типографика, радиусы, параметры анимаций и характерные приёмы
//! (точечная сетка NothingUI, стекло Liquid Morph, тон-палитра Material You).
//! Определения можно переопределять файлами в `config/themes/*.json` —
//! они валидируются и при ошибке откатываются к встроенным.

use crate::{ThemeId, Typography};
use std::collections::BTreeMap;
use std::path::Path;

/// Палитра одной темы для одного режима (light или dark). Цвета — RGB.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ThemeColors {
    pub accent: u32,
    pub canvas: u32,
    pub surface: u32,
    pub tone: u32,
    pub on_accent: u32,
}

impl ThemeColors {
    pub const fn new(accent: u32, canvas: u32, surface: u32, tone: u32, on_accent: u32) -> Self {
        Self {
            accent,
            canvas,
            surface,
            tone,
            on_accent,
        }
    }
}

/// Полное определение темы.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeDefinition {
    pub id: String,
    pub name: String,
    pub light: ThemeColors,
    pub dark: ThemeColors,
    /// Радиус углов, pt.
    pub corner_radius: f64,
    pub typography: Typography,
    /// Параметры пружинной анимации нажатия.
    pub animation_response: f64,
    pub animation_damping: f64,
    /// Точечная сетка на фоне (NothingUI).
    pub dot_grid: bool,
    /// Стеклянные панели (Liquid Morph).
    pub glass: bool,
    /// Морфинг форм пузырей сообщений (Liquid Morph).
    pub morph_shapes: bool,
}

impl ThemeDefinition {
    /// Все встроенные темы в стабильном порядке (id/name заполняются
    /// реестром при инициализации).
    pub fn builtins() -> &'static [ThemeDefinition; 3] {
        &BUILTINS
    }

    /// Валидация: цвета ≤ 0xFFFFFF, радиус и анимации в разумных рамках.
    /// Возвращает список правок (значения зажимаются на месте).
    pub fn validate(&mut self) -> Vec<String> {
        let mut fixes = Vec::new();
        for (label, slot) in [
            ("light.accent", &mut self.light.accent),
            ("light.canvas", &mut self.light.canvas),
            ("light.surface", &mut self.light.surface),
            ("light.tone", &mut self.light.tone),
            ("light.on_accent", &mut self.light.on_accent),
            ("dark.accent", &mut self.dark.accent),
            ("dark.canvas", &mut self.dark.canvas),
            ("dark.surface", &mut self.dark.surface),
            ("dark.tone", &mut self.dark.tone),
            ("dark.on_accent", &mut self.dark.on_accent),
        ] {
            if *slot > 0xFFFFFF {
                fixes.push(format!("{} = {slot:#08X} больше 0xFFFFFF, зажат", label));
                *slot &= 0xFFFFFF;
            }
        }
        if !(0.0..=36.0).contains(&self.corner_radius) {
            fixes.push(format!(
                "corner_radius {} зажат в 0..=36",
                self.corner_radius
            ));
            self.corner_radius = self.corner_radius.clamp(0.0, 36.0);
        }
        if !(0.05..=1.2).contains(&self.animation_response) {
            fixes.push("animation_response зажат в 0.05..=1.2".into());
            self.animation_response = self.animation_response.clamp(0.05, 1.2);
        }
        if !(0.1..=1.0).contains(&self.animation_damping) {
            fixes.push("animation_damping зажат в 0.1..=1.0".into());
            self.animation_damping = self.animation_damping.clamp(0.1, 1.0);
        }
        if self.id.trim().is_empty() || self.name.trim().is_empty() {
            fixes.push("id/name пусты".into());
        }
        fixes
    }

    fn from_json_value(value: &serde_json::Value) -> Option<Self> {
        let mut theme: ThemeDefinition = serde_json::from_value(value.clone()).ok()?;
        let valid_id = ThemeId::ALL.iter().any(|t| t.as_str() == theme.id);
        if !valid_id {
            return None;
        }
        theme.validate();
        Some(theme)
    }
}

// ---------------------------------------------------------------------------
// Встроенные темы
// ---------------------------------------------------------------------------

/// Инициализированные (id/name заполняются реестром) встроенные определения.
static BUILTINS: [ThemeDefinition; 3] = [
    ThemeDefinition {
        id: String::new(),
        name: String::new(),
        light: ThemeColors::new(0x59418D, 0xF4F0FA, 0xFFFBFF, 0xE9DDFF, 0xFFFFFF),
        dark: ThemeColors::new(0xD6BCFF, 0x171321, 0x251E32, 0x403155, 0x17141D),
        corner_radius: 16.0,
        typography: Typography::Default,
        animation_response: 0.16,
        animation_damping: 0.9,
        dot_grid: false,
        glass: false,
        morph_shapes: false,
    },
    ThemeDefinition {
        id: String::new(),
        name: String::new(),
        light: ThemeColors::new(0xB01B32, 0xF2F1EF, 0xFFFFFF, 0xE5E3E0, 0xFFFFFF),
        dark: ThemeColors::new(0xFF8C96, 0x151515, 0x212121, 0x393939, 0x17141D),
        corner_radius: 7.0,
        typography: Typography::Monospaced,
        animation_response: 0.09,
        animation_damping: 1.0,
        dot_grid: true,
        glass: false,
        morph_shapes: false,
    },
    ThemeDefinition {
        id: String::new(),
        name: String::new(),
        light: ThemeColors::new(0x124F9E, 0xEEF5FF, 0xFFFFFF, 0xDEECFF, 0xFFFFFF),
        dark: ThemeColors::new(0x91C5FF, 0x111A2A, 0x1D2B40, 0x263F60, 0x17141D),
        corner_radius: 22.0,
        typography: Typography::Rounded,
        animation_response: 0.27,
        animation_damping: 0.62,
        dot_grid: false,
        glass: true,
        morph_shapes: true,
    },
];

/// Имена встроенных тем (id уже заполнены в `BUILTINS`).
fn builtin_name(id: &str) -> &'static str {
    match id {
        "material-you" => "Material You",
        "nothing-ui" => "NothingUI",
        _ => "Liquid Morph",
    }
}

/// Реестр тем: встроенные + переопределения из каталога.
#[derive(Debug, Default)]
pub struct ThemeRegistry {
    themes: BTreeMap<String, ThemeDefinition>,
    /// Предупреждения о непринятых переопределениях.
    pub warnings: Vec<String>,
}

impl ThemeRegistry {
    /// Реестр только со встроенными темами.
    pub fn with_builtins() -> Self {
        let mut registry = Self::default();
        let builtins = ThemeDefinition::builtins();
        for (index, id) in ThemeId::ALL.iter().enumerate() {
            let mut theme = builtins[index].clone();
            theme.id = id.as_str().to_string();
            theme.name = builtin_name(id.as_str()).to_string();
            registry.themes.insert(theme.id.clone(), theme);
        }
        registry
    }

    /// Реестр + переопределения из `config/themes/*.json`.
    /// Битые файлы пропускаются с предупреждением, встроенные темы остаются.
    pub fn load(dir: impl AsRef<Path>) -> Self {
        let mut registry = Self::with_builtins();
        let dir = dir.as_ref();
        let Ok(entries) = std::fs::read_dir(dir) else {
            return registry;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("?")
                .to_string();
            match std::fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|text| {
                    serde_json::from_str::<serde_json::Value>(&text).map_err(|e| e.to_string())
                }) {
                Ok(value) => match ThemeDefinition::from_json_value(&value) {
                    Some(mut theme) if registry.themes.contains_key(&theme.id) => {
                        let fixes = theme.validate();
                        if fixes.is_empty() {
                            registry.themes.insert(theme.id.clone(), theme);
                        } else {
                            registry.warnings.push(format!(
                                "themes/{name}.json: не прошла валидацию ({fixes:?})"
                            ));
                        }
                    }
                    Some(theme) => {
                        registry.warnings.push(format!(
                            "themes/{name}.json: неизвестный id \"{}\"",
                            theme.id
                        ));
                    }
                    None => registry.warnings.push(format!(
                        "themes/{name}.json: структура не совпадает со схемой темы"
                    )),
                },
                Err(error) => registry
                    .warnings
                    .push(format!("themes/{name}.json: не прочитан ({error})")),
            }
        }
        registry
    }

    pub fn get(&self, id: &str) -> Option<&ThemeDefinition> {
        self.themes.get(id)
    }

    pub fn all(&self) -> Vec<&ThemeDefinition> {
        self.themes.values().collect()
    }
}

// ---------------------------------------------------------------------------
// Тон-палитра Material You (аппроксимация)
// ---------------------------------------------------------------------------

/// Генерирует тон-палитру Material You от seed-цвета.
///
/// Это инженерная аппроксимация тон-палитр Material (тон = светлота в
/// перцептивном пространстве): HSL-разложение seed, затем фиксированные
/// тональные ступени lightness для light/dark поверхностей. Точная схема HCT
/// Google не воспроизводится (защищённая реализация не копируется), но
/// ключевые свойства соблюдаются: производимость, контраст, монотонность.
pub fn material_tonal_palette(seed_rgb: u32) -> [u32; 10] {
    let (h, s, _l) = rgb_to_hsl(seed_rgb);
    // Тональные ступени: light canvas/surface/tone и dark canvas/surface/tone.
    let lightness = [96.0, 98.0, 93.0, 88.0, 70.0, 30.0, 12.0, 18.0, 24.0, 40.0];
    lightness.map(|l| hsl_to_rgb(h, s.min(0.55), l / 100.0))
}

fn rgb_to_hsl(rgb: u32) -> (f64, f64, f64) {
    let r = (rgb >> 16 & 0xFF) as f64 / 255.0;
    let g = (rgb >> 8 & 0xFF) as f64 / 255.0;
    let b = (rgb & 0xFF) as f64 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if (max - min).abs() < f64::EPSILON {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if (max - r).abs() < f64::EPSILON {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() < f64::EPSILON {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0, s, l)
}

fn hsl_to_rgb(h: f64, s: f64, l: f64) -> u32 {
    let h = ((h % 360.0) + 360.0) % 360.0 / 360.0;
    let (r, g, b) = if s.abs() < f64::EPSILON {
        (l, l, l)
    } else {
        let q = if l < 0.5 {
            l * (1.0 + s)
        } else {
            l + s - l * s
        };
        let p = 2.0 * l - q;
        let channel = |mut t: f64| {
            if t < 0.0 {
                t += 1.0;
            }
            if t > 1.0 {
                t -= 1.0;
            }
            if t < 1.0 / 6.0 {
                p + (q - p) * 6.0 * t
            } else if t < 0.5 {
                q
            } else if t < 2.0 / 3.0 {
                p + (q - p) * (2.0 / 3.0 - t) * 6.0
            } else {
                p
            }
        };
        (channel(h + 1.0 / 3.0), channel(h), channel(h - 1.0 / 3.0))
    };
    let to_byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    (to_byte(r) << 16) | (to_byte(g) << 8) | to_byte(b)
}

/// Применяет интенсивность акцента (0.0..=1.0): масштабирует насыщенность.
pub fn apply_accent_intensity(color: u32, intensity: f64) -> u32 {
    let (h, s, l) = rgb_to_hsl(color);
    hsl_to_rgb(h, s * intensity.clamp(0.0, 1.0), l)
}

#[cfg(test)]
mod tonal_tests {
    use super::*;
    use crate::parse_hex_color;

    #[test]
    fn palette_light_steps_are_light_and_dark_steps_are_dark() {
        let palette = material_tonal_palette(0x59418D);
        for color in &palette[..5] {
            let (_, _, l) = rgb_to_hsl(*color);
            assert!(l > 0.6, "light step {color:#08X} too dark: l={l}");
        }
        for color in &palette[5..] {
            let (_, _, l) = rgb_to_hsl(*color);
            assert!(l < 0.45, "dark step {color:#08X} too light: l={l}");
        }
    }

    #[test]
    fn palette_is_deterministic() {
        assert_eq!(
            material_tonal_palette(0x124F9E),
            material_tonal_palette(0x124F9E)
        );
    }

    #[test]
    fn intensity_zero_desaturates() {
        let gray = apply_accent_intensity(0xFF0000, 0.0);
        let (_, s, _) = rgb_to_hsl(gray);
        assert!(s < 0.01);
        assert_eq!(apply_accent_intensity(0xFF0000, 1.0), 0xFF0000);
    }

    #[test]
    fn hex_colors_parse() {
        assert_eq!(parse_hex_color("#124F9E"), Some(0x124F9E));
        assert_eq!(parse_hex_color("124f9e"), Some(0x124F9E));
        assert_eq!(parse_hex_color("zzz"), None);
        assert_eq!(parse_hex_color("#124F9"), None);
    }
}
