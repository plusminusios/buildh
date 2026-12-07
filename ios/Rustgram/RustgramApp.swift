import SwiftUI

@main
struct RustgramApp: App {
    @StateObject private var model = AppModel()
    @AppStorage("rustgramAppearance") private var storedAppearance = ""
    @AppStorage("liquidGlassEnabled") private var legacyGlassEnabled = true
    @Environment(\.scenePhase) private var scenePhase

    var body: some Scene {
        WindowGroup {
            let appearance = RustgramAppearance.resolve(storedAppearance, legacyGlassEnabled: legacyGlassEnabled)
            ContentView(model: model)
                .environment(\.rustgramAppearance, appearance)
                .tint(appearance.palette.accent)
                .preferredColorScheme(model.colorScheme)
                .onChange(of: scenePhase) { phase in
                    // Плагины exteraGram получают AppEvent.PAUSE/RESUME.
                    model.handleScenePhase(phase)
                    // tg-ws-proxy: iOS приостанавливает фоновые сокеты.
                    model.handleWsProxyScenePhase(phase)
                }
                .onOpenURL { url in
                    // «Поделиться → Rustgram» на .plugin/.py файле.
                    model.installPlugin(at: url)
                }
        }
    }
}
