import SwiftUI

enum AppTheme: String, CaseIterable, Identifiable {
    case system
    case light
    case dark

    var id: String { rawValue }
    var title: String {
        switch self {
        case .system: return "Системная"
        case .light: return "Светлая"
        case .dark: return "Тёмная"
        }
    }
    var colorScheme: ColorScheme? {
        switch self {
        case .system: return nil
        case .light: return .light
        case .dark: return .dark
        }
    }
}

enum AppAccent: String, CaseIterable, Identifiable {
    case blue
    case cyan
    case green
    case purple
    case pink

    var id: String { rawValue }
    var title: String {
        switch self {
        case .blue: return "Синий"
        case .cyan: return "Голубой"
        case .green: return "Зелёный"
        case .purple: return "Фиолетовый"
        case .pink: return "Розовый"
        }
    }
    var color: Color {
        switch self {
        case .blue: return .blue
        case .cyan: return .cyan
        case .green: return .green
        case .purple: return .purple
        case .pink: return .pink
        }
    }
}

private struct GlassScreenModifier: ViewModifier {
    @AppStorage("liquidGlassEnabled") private var enabled = true

    func body(content: Content) -> some View {
        content
            .scrollContentBackground(enabled ? .hidden : .visible)
            .background(LiquidGlassBackdrop(enabled: enabled, animated: false))
            .toolbarBackground(
                enabled ? AnyShapeStyle(.ultraThinMaterial) : AnyShapeStyle(.bar),
                for: .navigationBar
            )
            .toolbarBackground(.visible, for: .navigationBar)
    }
}

private struct GlassCardModifier: ViewModifier {
    @AppStorage("liquidGlassEnabled") private var enabled = true
    let radius: CGFloat

    func body(content: Content) -> some View {
        content
            .background(
                enabled ? AnyShapeStyle(.regularMaterial) : AnyShapeStyle(Color(.secondarySystemBackground)),
                in: RoundedRectangle(cornerRadius: radius, style: .continuous)
            )
            .overlay {
                if enabled {
                    RoundedRectangle(cornerRadius: radius, style: .continuous)
                        .strokeBorder(
                            LinearGradient(
                                colors: [.white.opacity(0.42), .white.opacity(0.06)],
                                startPoint: .topLeading,
                                endPoint: .bottomTrailing
                            ),
                            lineWidth: 0.7
                        )
                }
            }
            .shadow(color: enabled ? .black.opacity(0.07) : .clear, radius: 12, y: 5)
    }
}

/// Фон строки списка в виде отдельной стеклянной карточки.
/// `material == false` — дешёвый полупрозрачный вариант для длинных списков:
/// без blur, но с бликом и границей, чтобы не нагружать GPU при прокрутке.
struct GlassRowBackground: View {
    @AppStorage("liquidGlassEnabled") private var enabled = true
    @Environment(\.colorScheme) private var colorScheme
    let radius: CGFloat
    let material: Bool

    var body: some View {
        Group {
            if enabled {
                if material {
                    RoundedRectangle(cornerRadius: radius, style: .continuous)
                        .fill(.regularMaterial)
                } else {
                    RoundedRectangle(cornerRadius: radius, style: .continuous)
                        .fill(Color.white.opacity(colorScheme == .dark ? 0.055 : 0.28))
                }
            } else {
                RoundedRectangle(cornerRadius: radius, style: .continuous)
                    .fill(Color(.secondarySystemBackground))
            }
        }
        .overlay {
            if enabled {
                RoundedRectangle(cornerRadius: radius, style: .continuous)
                    .strokeBorder(
                        LinearGradient(
                            colors: [
                                Color.white.opacity(colorScheme == .dark ? 0.16 : 0.50),
                                Color.white.opacity(0.03),
                            ],
                            startPoint: .topLeading,
                            endPoint: .bottomTrailing
                        ),
                        lineWidth: 0.6
                    )
            }
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 3)
    }
}

extension View {
    func glassScreen() -> some View {
        modifier(GlassScreenModifier())
    }

    func glassCard(radius: CGFloat = 20) -> some View {
        modifier(GlassCardModifier(radius: radius))
    }

    func glassRow(material: Bool = true, radius: CGFloat = 18) -> some View {
        self
            .listRowBackground(GlassRowBackground(radius: radius, material: material))
            .listRowSeparator(.hidden)
    }
}
