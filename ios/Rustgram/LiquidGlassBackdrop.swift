import SwiftUI

/// Лёгкая имитация Liquid Glass для iOS 16 без постоянной перерисовки GPU.
/// Слои статические: цвета и блики не анимируются, поэтому прокрутка
/// списков на iPhone X не вызывает постоянную перерисовку blur.
struct LiquidGlassBackdrop: View {
    let enabled: Bool
    let animated: Bool
    @Environment(\.colorScheme) private var colorScheme

    private var isDark: Bool { colorScheme == .dark }

    var body: some View {
        Group {
            if enabled {
                ZStack {
                    Color(.systemGroupedBackground)

                    LinearGradient(
                        colors: isDark
                            ? [Color.blue.opacity(0.30), Color.cyan.opacity(0.10), Color.purple.opacity(0.16)]
                            : [Color.blue.opacity(0.16), Color.cyan.opacity(0.07), Color.purple.opacity(0.09)],
                        startPoint: .topLeading,
                        endPoint: .bottomTrailing
                    )

                    RadialGradient(
                        colors: [Color.cyan.opacity(isDark ? 0.22 : 0.13), .clear],
                        center: .topLeading,
                        startRadius: 0,
                        endRadius: 300
                    )

                    RadialGradient(
                        colors: [Color.purple.opacity(isDark ? 0.18 : 0.10), .clear],
                        center: .bottomTrailing,
                        startRadius: 0,
                        endRadius: 340
                    )

                    // Верхний блик — намёк на стеклянную кромку, без blur.
                    LinearGradient(
                        colors: [
                            Color.white.opacity(isDark ? 0.055 : 0.30),
                            Color.white.opacity(0.0),
                        ],
                        startPoint: .top,
                        endPoint: .center
                    )
                }
            } else {
                Color(.systemGroupedBackground)
            }
        }
        .ignoresSafeArea()
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}
