import SwiftUI

struct SettingsView: View {
    @ObservedObject var model: AppModel
    let openArchive: () -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var showProfile = false
    @AppStorage("rustgramAppearance") private var storedAppearance = ""
    @Environment(\.rustgramAppearance) private var appearance

    // Локальное состояние, синхронизируемое с Rust-конфигом.
    @State private var darkMode: UiDarkMode = .system
    @State private var accentIntensity: Double = 1.0
    @State private var animations = true
    @State private var transparency = true
    @State private var logLevel: UiLogLevel = .info
    @State private var cacheMessages: Double = 400
    @State private var pluginBudget: Double = 4_000_000
    @State private var proxyEnabled = false
    @State private var proxyBind = "127.0.0.1:8085"
    @State private var proxyHeartbeat: Double = 30
    @State private var proxyMaxSessions: Double = 4
    @State private var proxyToken = ""
    @State private var loaded = false

    private var displayName: String {
        guard let me = model.me else { return "Профиль" }
        let name = "\(me.firstName) \(me.lastName)".trimmingCharacters(in: .whitespacesAndNewlines)
        if !name.isEmpty { return name }
        return me.username.isEmpty ? "Без имени" : "@\(me.username)"
    }

    var body: some View {
        List {
            Section {
                Button {
                    showProfile = true
                } label: {
                    HStack(spacing: 12) {
                        Avatar(title: displayName, photoPath: model.me?.photoPath, size: 56)
                        VStack(alignment: .leading, spacing: 4) {
                            Text(displayName)
                                .font(.system(.headline, design: appearance.typeDesign))
                                .foregroundStyle(.primary)
                            if let phone = model.me?.phoneNumber, !phone.isEmpty {
                                Text(phone)
                                    .font(.subheadline)
                                    .foregroundStyle(.secondary)
                            } else if let username = model.me?.username, !username.isEmpty {
                                Text("@\(username)")
                                    .font(.subheadline)
                                    .foregroundStyle(.secondary)
                            }
                        }
                    }
                    .padding(.vertical, 4)
                }
            }

            Section {
                NavigationLink {
                    GiftsView(model: model)
                } label: {
                    Label("Подарки", systemImage: "gift")
                }

                Button {
                    openArchive()
                    dismiss()
                } label: {
                    Label("Открыть архив", systemImage: "archivebox")
                }
            }

            Section("Плагины exteraGram") {
                Toggle(isOn: pluginEngineBinding) {
                    Label("Движок плагинов", systemImage: "puzzlepiece.extension")
                }
                NavigationLink {
                    PluginListView(model: model)
                } label: {
                    HStack {
                        Label("Установленные плагины", systemImage: "square.stack.3d.up")
                        Spacer(minLength: 6)
                        Text("\(model.plugins.count)")
                            .font(.system(.callout, design: appearance.typeDesign))
                            .foregroundStyle(.secondary)
                    }
                }
            }

            appearanceSection
            performanceSection
            networkSection
            applicationSection

            Section {
                Button("Выйти из аккаунта", role: .destructive) {
                    model.logout()
                    dismiss()
                }
            } footer: {
                Text("Выход завершает только эту сессию. Другие устройства не отключаются.")
            }
        }
        .scrollContentBackground(.hidden)
        .background(RustgramBackdrop())
        .navigationTitle("Настройки")
        .rustgramNavigationSurface()
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                Button("Готово") { dismiss() }
            }
        }
        .sheet(isPresented: $showProfile) {
            NavigationStack {
                ProfileView(model: model)
            }
        }
        .onAppear {
            model.refreshProfile()
            loadFromRust()
        }
    }

    // MARK: - Оформление (Material You / NothingUI / Liquid Morph)

    private var appearanceSection: some View {
        Section {
            ForEach(RustgramAppearance.allCases) { option in
                Button {
                    storedAppearance = option.rawValue
                    pushAppearance()
                } label: {
                    appearanceRow(option)
                }
                .buttonStyle(.plain)
                .listRowBackground(option == appearance ? appearance.palette.tone : appearance.palette.surface)
                .accessibilityAddTraits(option == appearance ? .isSelected : [])
            }

            Picker("Тёмная тема", selection: $darkMode) {
                Text("Системная").tag(UiDarkMode.system)
                Text("Светлая").tag(UiDarkMode.light)
                Text("Тёмная").tag(UiDarkMode.dark)
            }
            .onChange(of: darkMode) { _ in pushAppearance() }

            Toggle("Анимации", isOn: $animations)
                .onChange(of: animations) { _ in pushAppearance() }
            Toggle("Прозрачность и стекло", isOn: $transparency)
                .onChange(of: transparency) { _ in pushAppearance() }

            if appearance == .materialYou {
                VStack(alignment: .leading, spacing: 6) {
                    LabeledContent("Интенсивность акцента") {
                        Text("\(Int(accentIntensity * 100))%")
                            .foregroundStyle(.secondary)
                            .monospacedDigit()
                    }
                    Slider(value: $accentIntensity, in: 0...1, step: 0.05) {
                        Text("Интенсивность акцента")
                    }
                    .onChange(of: accentIntensity) { _ in pushAppearance() }
                    Text("Материал-подобное приглушение насыщенности акцента тон-палитры.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
        } header: {
            Text("Оформление")
        } footer: {
            Text("Темы загружаются из конфигурации ядра и переопределяются файлами в Documents/config/themes.")
        }
    }

    // MARK: - Производительность

    private var performanceSection: some View {
        Section {
            Picker("Уровень журнала", selection: $logLevel) {
                Text("Ошибки").tag(UiLogLevel.error)
                Text("Предупреждения").tag(UiLogLevel.warn)
                Text("Инфо").tag(UiLogLevel.info)
                Text("Отладка").tag(UiLogLevel.debug)
                Text("Трассировка").tag(UiLogLevel.trace)
            }
            .onChange(of: logLevel) { _ in pushPerformance() }

            VStack(alignment: .leading, spacing: 6) {
                LabeledContent("Кеш сообщений на чат") {
                    Text("\(Int(cacheMessages))")
                        .foregroundStyle(.secondary)
                        .monospacedDigit()
                }
                Slider(value: $cacheMessages, in: 50...2000, step: 50) {
                    Text("Кеш сообщений")
                }
                .onChange(of: cacheMessages) { _ in pushPerformance() }
            }

            Picker("Бюджет шагов плагинов", selection: $pluginBudget) {
                Text("1 млн").tag(Double(1_000_000))
                Text("4 млн").tag(Double(4_000_000))
                Text("10 млн").tag(Double(10_000_000))
            }
            .onChange(of: pluginBudget) { _ in pushPerformance() }
        } header: {
            Text("Производительность")
        } footer: {
            Text("Бюджет ограничивает один вызов интерпретатора плагинов: зависший плагин помечается ошибкой и не блокирует отправку.")
        }
    }

    // MARK: - Сеть: tg-ws-proxy

    private var networkSection: some View {
        Section {
            Toggle("WebSocket-мост к TDLib", isOn: $proxyEnabled)
                .onChange(of: proxyEnabled) { _ in pushNetwork() }
            if proxyEnabled {
                TextField("Адрес", text: $proxyBind)
                    .font(.system(.body, design: .monospaced))
                    .autocorrectionDisabled()
                    .textInputAutocapitalization(.never)
                    .onSubmit { pushNetwork() }
                Stepper("Heartbeat: \(Int(proxyHeartbeat)) с", value: $proxyHeartbeat, in: 5...120, step: 5)
                    .onChange(of: proxyHeartbeat) { _ in pushNetwork() }
                Stepper("Сессий: \(Int(proxyMaxSessions))", value: $proxyMaxSessions, in: 1...8, step: 1)
                    .onChange(of: proxyMaxSessions) { _ in pushNetwork() }
                SecureField("Токен (пусто — только localhost)", text: $proxyToken)
                    .onSubmit { pushNetwork() }
            }
            if let status = model.wsProxyStatus, status.running {
                LabeledContent("Состояние", value: "запущен · \(status.bind)")
                LabeledContent("Сессий", value: "\(status.sessionsActive) активн. / \(status.sessionsTotal) всего")
                LabeledContent("Запросы/ответы", value: "\(status.requestsIn) / \(status.responsesOut)")
                LabeledContent("Обновлений", value: "\(status.updatesBroadcast)")
                if !status.lastError.isEmpty {
                    Text(status.lastError)
                        .font(.caption)
                        .foregroundStyle(.red)
                }
                Button("Обновить статус") { model.refreshWsProxyStatus() }
            } else if proxyEnabled {
                Text("Мост запускается…")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .onAppear { model.refreshWsProxyStatus() }
            }
        } header: {
            Text("Сеть · tg-ws-proxy")
        } footer: {
            Text("Локальный WebSocket-мост к выделенному инстансу TDLib (отдельная сессия). Инструменты на устройстве говорят полным TDLib JSON API на ws://<адрес>. iOS может приостанавливать сокеты в фоне.")
        }
    }

    // MARK: - Приложение / Разработчик

    private var applicationSection: some View {
        Section("Приложение") {
            LabeledContent("Версия", value: Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "1.0")
            LabeledContent("Сборка", value: "iOS 16+ / TDLib 1.8.71")
            LabeledContent("TDLib (вендор)", value: "1.8.71")
            LabeledContent("api_id", value: model.needsCredentials ? "не заполнен" : "заполнен")

            if let path = URL(string: model.settings.configPath()) {
                Button {
                    UIPasteboard.general.string = model.settings.exportConfig()
                } label: {
                    Label("Скопировать конфиг (JSON)", systemImage: "doc.on.doc")
                }
                Button {
                    UIPasteboard.general.string = path.path
                } label: {
                    Label("Скопировать путь конфига", systemImage: "link")
                }
                LabeledContent("Схема конфига", value: "v\(model.settings.schemaVersion())")
            }
        }
    }

    // MARK: - Синхронизация с Rust

    private func loadFromRust() {
        guard !loaded else { return }
        loaded = true
        let appearanceSettings = model.settings.appearance()
        darkMode = appearanceSettings.darkMode
        accentIntensity = appearanceSettings.accentIntensity
        animations = appearanceSettings.animations
        transparency = appearanceSettings.transparency
        let performance = model.settings.performance()
        logLevel = performance.logLevel
        cacheMessages = Double(performance.cacheMaxMessagesPerChat)
        pluginBudget = Double(performance.pluginStepBudget)
        let network = model.networkSettings
        proxyEnabled = network.wsProxyEnabled
        proxyBind = network.wsProxyBind
        proxyHeartbeat = Double(network.wsProxyHeartbeatSecs)
        proxyMaxSessions = Double(network.wsProxyMaxSessions)
        proxyToken = network.wsProxyAuthToken
        model.refreshWsProxyStatus()
    }

    private func pushAppearance() {
        model.setAppearanceSetting(appearance,
                                   darkMode: darkMode,
                                   accentIntensity: accentIntensity,
                                   animations: animations,
                                   transparency: transparency)
    }

    private func pushPerformance() {
        model.savePerformance(logLevel: logLevel,
                              cacheMessages: UInt32(cacheMessages),
                              pluginBudget: UInt32(pluginBudget))
    }

    private func pushNetwork() {
        model.saveNetworkAndApplyProxy(enabled: proxyEnabled,
                                       bind: proxyBind,
                                       heartbeatSecs: UInt32(proxyHeartbeat),
                                       maxSessions: UInt32(proxyMaxSessions),
                                       token: proxyToken)
    }

    private var pluginEngineBinding: Binding<Bool> {
        Binding(
            get: { model.pluginsEngineEnabled },
            set: { model.setPluginsEngine($0) }
        )
    }

    private func appearanceRow(_ option: RustgramAppearance) -> some View {
        let palette = option.palette
        return HStack(spacing: 12) {
            ZStack {
                RustgramBackdrop()
                    .environment(\.rustgramAppearance, option)
                VStack(spacing: 4) {
                    RoundedRectangle(cornerRadius: max(option.cornerRadius / 3, 2))
                        .fill(palette.surface)
                        .frame(width: 26, height: 9)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    RoundedRectangle(cornerRadius: max(option.cornerRadius / 3, 2))
                        .fill(palette.accent)
                        .frame(width: 20, height: 9)
                        .frame(maxWidth: .infinity, alignment: .trailing)
                }
                .padding(7)
            }
            .frame(width: 52, height: 42)
            .clipShape(RoundedRectangle(cornerRadius: option.cornerRadius))
            .accessibilityHidden(true)

            VStack(alignment: .leading, spacing: 3) {
                Text(option.title)
                    .font(.system(.headline, design: option.typeDesign))
                    .foregroundStyle(.primary)
                Text(option.subtitle)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            }
            Spacer(minLength: 6)
            if option == appearance {
                Image(systemName: "checkmark.circle.fill")
                    .foregroundStyle(palette.accent)
                    .accessibilityHidden(true)
            }
        }
        .frame(minHeight: 44)
        .padding(.vertical, 4)
        .contentShape(Rectangle())
    }
}
