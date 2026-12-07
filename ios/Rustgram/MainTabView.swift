import SwiftUI

struct MainTabView: View {
    @ObservedObject var model: AppModel
    @State private var selectedTab = 1
    @State private var archiveRequest = 0
    @AppStorage("liquidGlassEnabled") private var liquidGlassEnabled = true
    @AppStorage("animationsEnabled") private var animationsEnabled = true

    var body: some View {
        TabView(selection: $selectedTab) {
            NavigationStack {
                ContactsView(model: model, embeddedInTab: true) {
                    selectedTab = 1
                }
            }
            .tabItem {
                Label("Контакты", systemImage: selectedTab == 0 ? "person.2.fill" : "person.2")
            }
            .tag(0)

            ChatListView(model: model, archiveRequest: archiveRequest)
                .tabItem {
                    Label("Чаты", systemImage: selectedTab == 1 ? "bubble.left.and.bubble.right.fill" : "bubble.left.and.bubble.right")
                }
                .badge(model.mainChats.reduce(0) { $0 + Int($1.unreadCount) })
                .tag(1)

            NavigationStack {
                SearchView(model: model)
            }
            .tabItem {
                Label("Поиск", systemImage: "magnifyingglass")
            }
            .tag(2)

            NavigationStack {
                SettingsView(model: model, embeddedInTab: true) {
                    archiveRequest += 1
                    selectedTab = 1
                }
            }
            .tabItem {
                Label("Настройки", systemImage: selectedTab == 3 ? "gearshape.fill" : "gearshape")
            }
            .tag(3)
        }
        .background(LiquidGlassBackdrop(enabled: liquidGlassEnabled, animated: animationsEnabled))
        .animation(animationsEnabled ? .easeInOut(duration: 0.22) : nil, value: selectedTab)
        .toolbarBackground(
            liquidGlassEnabled ? AnyShapeStyle(.ultraThinMaterial) : AnyShapeStyle(.bar),
            for: .tabBar
        )
        .toolbarBackground(.visible, for: .tabBar)
    }
}
