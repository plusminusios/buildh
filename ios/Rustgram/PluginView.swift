import SwiftUI
import UniformTypeIdentifiers

/// Список плагинов exteraGram: установка файлов, статусы, переход к настройкам.
struct PluginListView: View {
    @ObservedObject var model: AppModel
    @Environment(\.rustgramAppearance) private var appearance
    @State private var importerShown = false
    @State private var installMessage: String?

    var body: some View {
        List {
            Section {
                Toggle(isOn: engineBinding) {
                    VStack(alignment: .leading, spacing: 3) {
                        Text("Движок плагинов")
                            .font(.system(.headline, design: appearance.typeDesign))
                        Text("Выключенный движок выгружает все плагины")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
                .disabled(false)
            } footer: {
                Text("Rustgram исполняет плагины формата exteraGram в изолированном интерпретаторе: поддержаны жизненный цикл, настройки, хук on_send_message_hook и меню сообщений. Android/Java API (Xposed, рефлексия, PIP-пакеты) недоступны и отклоняются с объяснением.")
            }

            Section("Установленные") {
                if model.plugins.isEmpty {
                    Text("Нет установленных плагинов")
                        .foregroundStyle(.secondary)
                }
                ForEach(model.plugins, id: \.id) { plugin in
                    NavigationLink {
                        PluginDetailView(model: model, pluginId: plugin.id)
                    } label: {
                        pluginRow(plugin)
                    }
                }
            }

            Section {
                Button {
                    importerShown = true
                } label: {
                    Label("Установить из файла", systemImage: "square.and.arrow.down")
                }
            } footer: {
                Text("Поддерживаются файлы .plugin и .py (в том числе zip-архивы с main.py). Файл можно открыть из «Файлов» через «Поделиться → Rustgram».")
            }
        }
        .scrollContentBackground(.hidden)
        .background(RustgramBackdrop())
        .navigationTitle("Плагины")
        .rustgramNavigationSurface()
        .fileImporter(
            isPresented: $importerShown,
            allowedContentTypes: pluginTypes,
            allowsMultipleSelection: false
        ) { result in
            guard case .success(let urls) = result, let url = urls.first else { return }
            model.installPlugin(at: url)
            if let error = model.alert {
                installMessage = error
            }
        }
        .alert("Плагин", isPresented: alertBinding) {
            Button("Понятно", role: .cancel) {}
        } message: {
            Text(installMessage ?? "")
        }
        .onAppear { model.refreshPlugins() }
    }

    private var alertBinding: Binding<Bool> {
        Binding(get: { installMessage != nil }, set: { shown in
            if !shown { installMessage = nil }
        })
    }

    private var engineBinding: Binding<Bool> {
        Binding(
            get: { model.pluginsEngineEnabled },
            set: { model.setPluginsEngine($0) }
        )
    }

    private var pluginTypes: [UTType] {
        [.data, .pluginFile, .zip, .plainText, .pythonScript]
    }

    @ViewBuilder
    private func pluginRow(_ plugin: PluginInfo) -> some View {
        HStack(spacing: 12) {
            statusIcon(plugin.status)
                .font(.system(.body, design: appearance.typeDesign).bold())
                .frame(width: 28, height: 28)
                .background(statusColor(plugin.status).opacity(0.16), in: Circle())
                .accessibilityLabel(statusText(plugin.status))
            VStack(alignment: .leading, spacing: 3) {
                Text(plugin.name)
                    .font(.system(.headline, design: appearance.typeDesign))
                    .foregroundStyle(.primary)
                HStack(spacing: 6) {
                    Text("v\(plugin.version)")
                    if !plugin.author.isEmpty {
                        Text("·")
                        Text(plugin.author)
                    }
                }
                .font(.caption)
                .foregroundStyle(.secondary)
            }
            Spacer(minLength: 6)
            if !plugin.categories.isEmpty {
                Text(plugin.categories.joined(separator: ", "))
                    .font(.caption2)
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 3)
                    .background(appearance.palette.tone, in: Capsule())
            }
        }
        .frame(minHeight: 44)
        .padding(.vertical, 2)
    }

    private func statusIcon(_ status: PluginStatus) -> some View {
        switch status {
        case .loaded:
            return Image(systemName: "checkmark.circle.fill").foregroundStyle(.green)
        case .disabled:
            return Image(systemName: "circle.dashed").foregroundStyle(Color.secondary)
        case .error:
            return Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.red)
        }
    }

    private func statusColor(_ status: PluginStatus) -> Color {
        switch status {
        case .loaded: return .green
        case .disabled: return .secondary
        case .error: return .red
        }
    }

    private func statusText(_ status: PluginStatus) -> String {
        switch status {
        case .loaded: return "Плагин работает"
        case .disabled: return "Плагин выключен"
        case .error: return "Ошибка плагина"
        }
    }
}

extension UTType {
    /// .plugin — python-файл или zip без зарегистрированного системного типа.
    static var pluginFile: UTType {
        UTType(filenameExtension: "plugin") ?? .data
    }
}

/// Экран одного плагина: описание, метаданные, настройки, журнал, удаление.
struct PluginDetailView: View {
    @ObservedObject var model: AppModel
    let pluginId: String
    @Environment(\.rustgramAppearance) private var appearance
    @State private var settings: [PluginSettingsRow] = []
    @State private var settingsError: String?
    @State private var logs: [String] = []
    @State private var confirmRemove = false
    @State private var boolValues: [String: Bool] = [:]
    @State private var intValues: [String: Int64] = [:]
    @State private var textValues: [String: String] = [:]

    private var plugin: PluginInfo? {
        model.plugins.first { $0.id == pluginId }
    }

    var body: some View {
        List {
            if let plugin {
                statusSection(plugin)
                metaSection(plugin)
                if plugin.status == .loaded && plugin.hasSettings {
                    settingsSection
                }
                logsSection
                removeSection
            } else {
                Text("Плагин не найден")
                    .foregroundStyle(.secondary)
            }
        }
        .scrollContentBackground(.hidden)
        .background(RustgramBackdrop())
        .navigationTitle(plugin?.name ?? "Плагин")
        .navigationBarTitleDisplayMode(.inline)
        .rustgramNavigationSurface()
        .onAppear { reload() }
        .refreshable { reload() }
        .confirmationDialog(
            "Удалить плагин «\(plugin?.name ?? "")»?",
            isPresented: $confirmRemove,
            titleVisibility: .visible
        ) {
            Button("Удалить", role: .destructive) {
                model.removePlugin(pluginId)
            }
        } message: {
            Text("Исходник и настройки плагина будут удалены с устройства.")
        }
    }

    private func reload() {
        model.refreshPlugins()
        if plugin?.status == .loaded {
            settings = model.pluginSettings(for: pluginId)
            // Значения по умолчанию показываем до первого изменения.
            for row in settings {
                switch row.kind {
                case .`switch`:
                    boolValues[row.key ?? ""] = row.defaultBool
                case .selector:
                    intValues[row.key ?? ""] = row.defaultInt
                case .input, .editText:
                    textValues[row.key ?? ""] = row.defaultText
                default:
                    break
                }
            }
            model.loadPluginLogs(pluginId)
            logs = model.pluginLogs
        } else {
            settings = []
            logs = []
        }
    }

    @ViewBuilder
    private func statusSection(_ plugin: PluginInfo) -> some View {
        Section {
            Toggle(isOn: enabledBinding) {
                VStack(alignment: .leading, spacing: 3) {
                    Text(plugin.status == .loaded ? "Включён" : "Выключен")
                        .font(.system(.headline, design: appearance.typeDesign))
                    Text(plugin.status == .loaded
                         ? "Плагин исполняется"
                         : "Включите, чтобы плагин работал")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
            .disabled(!model.pluginsEngineEnabled)
        } footer: {
            if !model.pluginsEngineEnabled {
                Text("Сначала включите движок плагинов в разделе «Плагины».")
            }
        }

        if let warning = plugin.warning {
            Section {
                Label(warning, systemImage: "info.circle")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }
        }

        if let error = plugin.errorMessage, plugin.status == .error {
            Section("Ошибка") {
                Label(error, systemImage: "exclamationmark.triangle.fill")
                    .foregroundStyle(.red)
                    .font(.footnote)
            }
        }

        if !plugin.description.isEmpty {
            Section("Описание") {
                Text(plugin.description)
                    .font(.callout)
            }
        }
    }

    private var enabledBinding: Binding<Bool> {
        Binding(
            get: { plugin?.status == .loaded },
            set: { on in
                if on {
                    model.enablePlugin(pluginId)
                } else {
                    model.disablePlugin(pluginId)
                }
                // Перезагружаем настройки после смены состояния.
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { reload() }
            }
        )
    }

    @ViewBuilder
    private func metaSection(_ plugin: PluginInfo) -> some View {
        Section("О плагине") {
            LabeledContent("Идентификатор", value: plugin.id)
            LabeledContent("Версия", value: plugin.version)
            if !plugin.author.isEmpty {
                LabeledContent("Автор", value: plugin.author)
            }
            if !plugin.categories.isEmpty {
                LabeledContent("Категории", value: plugin.categories.joined(separator: ", "))
            }
        }
    }

    @ViewBuilder
    private var settingsSection: some View {
        Section("Настройки") {
            if let error = settingsError {
                Label(error, systemImage: "exclamationmark.triangle.fill")
                    .foregroundStyle(.red)
                    .font(.footnote)
            } else if settings.isEmpty {
                Text("У плагина нет настроек")
                    .foregroundStyle(.secondary)
            }
            ForEach(Array(settings.enumerated()), id: \.offset) { _, row in
                settingsRow(row)
            }
        }
    }

    @ViewBuilder
    private func settingsRow(_ row: PluginSettingsRow) -> some View {
        switch row.kind {
        case .header:
            Text(row.text)
                .font(.system(.footnote, design: appearance.typeDesign).bold())
                .foregroundStyle(.secondary)
                .textCase(.uppercase)
        case .divider:
            if row.text.isEmpty {
                Divider()
            } else {
                Text(row.text)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        case .`switch`:
            Toggle(isOn: boolBinding(row)) {
                rowLabel(row.text, row.subtext, row.icon)
            }
        case .input:
            VStack(alignment: .leading, spacing: 6) {
                rowLabel(row.text, row.subtext, row.icon)
                TextField(row.text, text: textBinding(row))
                    .textFieldStyle(.roundedBorder)
            }
            .padding(.vertical, 2)
        case .editText:
            VStack(alignment: .leading, spacing: 6) {
                rowLabel(row.text, row.subtext, row.icon)
                TextEditor(text: textBinding(row))
                    .frame(minHeight: 72)
                    .font(.body.monospaced())
                    .scrollContentBackground(.hidden)
                    .background(appearance.palette.tone, in: RoundedRectangle(cornerRadius: 8))
            }
            .padding(.vertical, 2)
        case .selector:
            if let key = row.key, !row.items.isEmpty {
                Picker(selection: intBinding(row)) {
                    ForEach(Array(row.items.enumerated()), id: \.offset) { index, item in
                        Text(item).tag(Int64(index))
                    }
                } label: {
                    rowLabel(row.text, row.subtext, row.icon)
                }
            }
        case .text:
            HStack(spacing: 10) {
                if let icon = row.icon, !icon.isEmpty {
                    Image(systemName: "gearshape")
                        .foregroundStyle(row.isRed ? .red : appearance.palette.accent)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text(row.text)
                        .foregroundStyle(row.isRed ? .red : (row.isAccent ? appearance.palette.accent : .primary))
                    if let subtext = row.subtext {
                        Text(subtext)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
            }
            .frame(minHeight: 44)
        }
    }

    private func rowLabel(_ text: String, _ subtext: String?, _ icon: String?) -> some View {
        HStack(spacing: 10) {
            if let icon, !icon.isEmpty {
                Image(systemName: "gearshape")
                    .foregroundStyle(appearance.palette.accent)
                    .frame(width: 24)
            }
            VStack(alignment: .leading, spacing: 2) {
                Text(text)
                if let subtext, !subtext.isEmpty {
                    Text(subtext)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
        }
        .frame(minHeight: 40, alignment: .leading)
    }

    private func boolBinding(_ row: PluginSettingsRow) -> Binding<Bool> {
        let key = row.key ?? ""
        return Binding(
            get: { boolValues[key] ?? row.defaultBool },
            set: { value in
                boolValues[key] = value
                model.setPluginSettingBool(pluginId, key: key, value: value)
            }
        )
    }

    private func intBinding(_ row: PluginSettingsRow) -> Binding<Int64> {
        let key = row.key ?? ""
        return Binding(
            get: { intValues[key] ?? row.defaultInt },
            set: { value in
                intValues[key] = value
                model.setPluginSettingInt(pluginId, key: key, value: value)
            }
        )
    }

    private func textBinding(_ row: PluginSettingsRow) -> Binding<String> {
        let key = row.key ?? ""
        return Binding(
            get: { textValues[key] ?? row.defaultText },
            set: { value in
                textValues[key] = value
                model.setPluginSettingText(pluginId, key: key, value: value)
            }
        )
    }

    @ViewBuilder
    private var logsSection: some View {
        if !logs.isEmpty {
            Section("Журнал плагина") {
                ForEach(Array(logs.enumerated()), id: \.offset) { _, line in
                    Text(line)
                        .font(.system(.caption2, design: .monospaced))
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                }
            }
        }
    }

    @ViewBuilder
    private var removeSection: some View {
        Section {
            Button("Удалить плагин", role: .destructive) {
                confirmRemove = true
            }
        }
    }
}
