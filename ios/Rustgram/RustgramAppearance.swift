import SwiftUI
import UIKit

/// Три визуальные системы Rustgram: Material You, NothingUI, Liquid Morph.
///
/// Идентичность темы — enum (как раньше, для @AppStorage и environment);
/// данные (палитры, радиусы, анимации, приёмы) приходят из Rust
/// (`AppSettings.themes()`, валидация и переопределения — на стороне ядра).
/// Если Rust-данные недоступны, используются вкомпиленные значения.
enum RustgramAppearance: String, CaseIterable, Identifiable {
    case materialYou = "material-you"
    case nothingUi = "nothing-ui"
    case liquidMorph = "liquid-morph"

    var id: String { rawValue }

    /// Миграция: прежние имена тем (liquidmorph/material3/dot) узнаваемы.
    static func resolve(_ stored: String, legacyGlassEnabled: Bool) -> Self {
        switch stored {
        case "dot", "nothing-ui": return .nothingUi
        case "material3", "material-you": return .materialYou
        case "liquidmorph", "liquid-morph": return .liquidMorph
        default:
            return Self(rawValue: stored) ?? (legacyGlassEnabled ? .liquidMorph : .nothingUi)
        }
    }

    // --- Данные темы из Rust (обновляются на старте приложения) ---

    /// Определения тем из Configuration Manager.
    private(set) static var definitions: [String: UiThemeDefinition] = [:]
    /// Глобальные настройки внешнего вида (из Rust-конфига).
    private(set) static var animationsEnabled = true
    private(set) static var transparencyEnabled = true
    private(set) static var accentIntensity = 1.0

    /// Загружает темы и параметры внешнего вида из Rust. Вызывается один раз
    /// при старте (RustgramApp) — после этого все view получают данные через
    /// обычный environment, без изменения своих вызовов.
    static func load(from settings: AppSettings) {
        let appearance = settings.appearance()
        animationsEnabled = appearance.animations
        transparencyEnabled = appearance.transparency
        accentIntensity = appearance.accentIntensity.clamped(to: 0...1)
        var map: [String: UiThemeDefinition] = [:]
        for definition in settings.themes() {
            map[definition.id] = definition
        }
        definitions = map
    }

    var definition: UiThemeDefinition? { RustgramAppearance.definitions[rawValue] }

    // --- Публичный API (совпадает с прежним) ---

    var title: String {
        definition?.name ?? fallbackTitle
    }

    private var fallbackTitle: String {
        switch self {
        case .materialYou: return "Material You"
        case .nothingUi: return "NothingUI"
        case .liquidMorph: return "Liquid Morph"
        }
    }

    var subtitle: String {
        switch self {
        case .materialYou: return "Тон-палитры и адаптивные поверхности"
        case .nothingUi: return "Монохром, точечная сетка, красный акцент"
        case .liquidMorph: return "Стекло, слои и мягкий морфинг форм"
        }
    }

    var palette: Palette {
        let intensity = RustgramAppearance.accentIntensity
        if let definition {
            var colors = Palette(
                accent: definition.accentLight,
                accentDark: definition.accentDark,
                canvas: definition.canvasLight,
                canvasDark: definition.canvasDark,
                surface: definition.surfaceLight,
                surfaceDark: definition.surfaceDark,
                tone: definition.toneLight,
                toneDark: definition.toneDark,
                onAccent: definition.onAccentLight,
                onAccentDark: definition.onAccentDark
            )
            if self == .materialYou {
                colors = colors.withAccentIntensity(intensity)
            }
            return colors
        }
        // Вкомпиленный запас (совпадает со встроенными темами Rust).
        switch self {
        case .materialYou:
            return Palette(accent: 0x59418D, accentDark: 0xD6BCFF,
                           canvas: 0xF4F0FA, canvasDark: 0x171321,
                           surface: 0xFFFBFF, surfaceDark: 0x251E32,
                           tone: 0xE9DDFF, toneDark: 0x403155,
                           onAccent: 0xFFFFFF, onAccentDark: 0x17141D)
        case .nothingUi:
            return Palette(accent: 0xB01B32, accentDark: 0xFF8C96,
                           canvas: 0xF2F1EF, canvasDark: 0x151515,
                           surface: 0xFFFFFF, surfaceDark: 0x212121,
                           tone: 0xE5E3E0, toneDark: 0x393939,
                           onAccent: 0xFFFFFF, onAccentDark: 0x17141D)
        case .liquidMorph:
            return Palette(accent: 0x124F9E, accentDark: 0x91C5FF,
                           canvas: 0xEEF5FF, canvasDark: 0x111A2A,
                           surface: 0xFFFFFF, surfaceDark: 0x1D2B40,
                           tone: 0xDEECFF, toneDark: 0x263F60,
                           onAccent: 0xFFFFFF, onAccentDark: 0x17141D)
        }
    }

    var cornerRadius: CGFloat {
        definition.map { CGFloat($0.cornerRadius) } ?? fallbackCornerRadius
    }

    private var fallbackCornerRadius: CGFloat {
        switch self {
        case .materialYou: return 16
        case .nothingUi: return 7
        case .liquidMorph: return 22
        }
    }

    var typeDesign: Font.Design {
        switch definition?.typography {
        case "monospaced": return .monospaced
        case "rounded": return .rounded
        default:
            switch self {
            case .materialYou: return .default
            case .nothingUi: return .monospaced
            case .liquidMorph: return .rounded
            }
        }
    }

    /// nil, если анимации выключены в настройках или это NothingUI
    /// (по канону темы — мгновенный отклик).
    var pressAnimation: Animation? {
        guard RustgramAppearance.animationsEnabled else { return nil }
        let response = definition.map { $0.animationResponse } ?? 0.2
        let damping = definition.map { $0.animationDamping } ?? 0.8
        switch self {
        case .nothingUi:
            return .easeOut(duration: min(response, 0.1))
        default:
            return .spring(response: response, dampingFraction: damping)
        }
    }

    var usesGlass: Bool {
        (definition?.glass ?? (self == .liquidMorph)) && RustgramAppearance.transparencyEnabled
    }

    var showsDotGrid: Bool { definition?.dotGrid ?? (self == .nothingUi) }
    var morphsShapes: Bool { definition?.morphShapes ?? (self == .liquidMorph) }

    // --- Палитра ---

    struct Palette {
        let accent: Color
        let canvas: Color
        let surface: Color
        let tone: Color
        let onAccent: Color

        init(accent: UInt32, accentDark: UInt32,
             canvas: UInt32, canvasDark: UInt32,
             surface: UInt32, surfaceDark: UInt32,
             tone: UInt32, toneDark: UInt32,
             onAccent: UInt32, onAccentDark: UInt32) {
            self.accent = Palette.adaptive(light: accent, dark: accentDark)
            self.canvas = Palette.adaptive(light: canvas, dark: canvasDark)
            self.surface = Palette.adaptive(light: surface, dark: surfaceDark)
            self.tone = Palette.adaptive(light: tone, dark: toneDark)
            self.onAccent = Palette.adaptive(light: onAccent, dark: onAccentDark)
        }

        /// Материал-подобное приглушение акцента по интенсивности (HSB).
        func withAccentIntensity(_ intensity: Double) -> Palette {
            let uiAccent = UIColor(accent)
            var hue: CGFloat = 0, saturation: CGFloat = 0, brightness: CGFloat = 0, alpha: CGFloat = 0
            guard uiAccent.getHue(&hue, saturation: &saturation, brightness: &brightness, alpha: &alpha)
            else { return self }
            let adjusted = UIColor(hue: hue,
                                   saturation: saturation * CGFloat(intensity),
                                   brightness: brightness,
                                   alpha: alpha)
            return Palette(accentColor: Color(uiColor: adjusted),
                           canvas: canvas, surface: surface, tone: tone, onAccent: onAccent)
        }

        init(accentColor: Color, canvas: Color, surface: Color, tone: Color, onAccent: Color) {
            self.accent = accentColor
            self.canvas = canvas
            self.surface = surface
            self.tone = tone
            self.onAccent = onAccent
        }

        private static func adaptive(light: UInt32, dark: UInt32) -> Color {
            Color(uiColor: UIColor { traits in
                let hex = traits.userInterfaceStyle == .dark ? dark : light
                return UIColor(red: Double((hex >> 16) & 255) / 255,
                               green: Double((hex >> 8) & 255) / 255,
                               blue: Double(hex & 255) / 255,
                               alpha: 1)
            })
        }
    }
}

private extension Comparable {
    func clamped(to range: ClosedRange<Self>) -> Self {
        min(max(self, range.lowerBound), range.upperBound)
    }
}

private struct RustgramAppearanceKey: EnvironmentKey {
    static let defaultValue: RustgramAppearance = .liquidMorph
}

extension EnvironmentValues {
    var rustgramAppearance: RustgramAppearance {
        get { self[RustgramAppearanceKey.self] }
        set { self[RustgramAppearanceKey.self] = newValue }
    }
}

struct RustgramBackdrop: View {
    @Environment(\.rustgramAppearance) private var appearance

    var body: some View {
        let palette = appearance.palette
        palette.canvas.overlay {
            switch appearance {
            case .liquidMorph:
                // Слои глубины: два мягких градиента поверх стеклянных панелей.
                ZStack {
                    RadialGradient(colors: [palette.accent.opacity(0.20), .clear],
                                   center: .topTrailing, startRadius: 0, endRadius: 460)
                    RadialGradient(colors: [palette.tone.opacity(0.45), .clear],
                                   center: .bottomLeading, startRadius: 0, endRadius: 380)
                }
            case .materialYou:
                EmptyView()
            case .nothingUi:
                // Точечная сетка — фирменный приём NothingUI.
                Canvas { context, size in
                    var dots = Path()
                    for x in stride(from: 7.0, to: size.width, by: 14) {
                        for y in stride(from: 7.0, to: size.height, by: 14) {
                            dots.addEllipse(in: CGRect(x: x, y: y, width: 1.5, height: 1.5))
                        }
                    }
                    context.fill(dots, with: .color(.secondary.opacity(0.35)))
                }
            }
        }
        .ignoresSafeArea()
        .accessibilityHidden(true)
        .allowsHitTesting(false)
    }
}

struct RustgramUnreadBadge: View {
    @Environment(\.rustgramAppearance) private var appearance
    let count: UInt32

    var body: some View {
        Text(count > 99 ? "99+" : String(count))
            .font(.system(.caption2, design: appearance.typeDesign).bold())
            .foregroundStyle(appearance.palette.onAccent)
            .padding(.horizontal, 8)
            .padding(.vertical, 4)
            .background(appearance.palette.accent, in: RoundedRectangle(cornerRadius: appearance.cornerRadius))
            .fixedSize()
            .accessibilityLabel("Непрочитанных: \(count)")
    }
}

struct RustgramConversationRowBackground: View {
    @Environment(\.rustgramAppearance) private var appearance
    let isUnread: Bool

    var body: some View {
        let fill = isUnread ? appearance.palette.tone : appearance.palette.surface
        if appearance.morphsShapes {
            fill
        } else {
            RoundedRectangle(cornerRadius: appearance.cornerRadius)
                .fill(fill)
                .padding(.horizontal, 8)
                .padding(.vertical, appearance == .materialYou ? 4 : 2)
        }
    }
}

struct RustgramPressStyle: ButtonStyle {
    @Environment(\.rustgramAppearance) private var appearance
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed && !reduceMotion && appearance != .nothingUi ? 0.91 : 1)
            .opacity(configuration.isPressed ? 0.78 : 1)
            .animation(reduceMotion ? nil : appearance.pressAnimation, value: configuration.isPressed)
    }
}

private struct RustgramNavigationSurface: ViewModifier {
    @Environment(\.rustgramAppearance) private var appearance
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency

    func body(content: Content) -> some View {
        content
            .toolbarBackground(appearance.panelStyle(reduceTransparency: reduceTransparency), for: .navigationBar)
            .toolbarBackground(.visible, for: .navigationBar)
    }
}

extension RustgramAppearance {
    func panelStyle(reduceTransparency: Bool) -> AnyShapeStyle {
        if usesGlass && !reduceTransparency {
            return AnyShapeStyle(.regularMaterial)
        }
        return AnyShapeStyle(palette.surface)
    }
}

extension View {
    func rustgramNavigationSurface() -> some View {
        modifier(RustgramNavigationSurface())
    }
}
