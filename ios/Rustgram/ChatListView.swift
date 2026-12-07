import SwiftUI
import UIKit

struct ChatListView: View {
    @ObservedObject var model: AppModel
    @State private var searchText = ""
    @State private var showProfile = false
    @State private var showContacts = false

    @State private var showArchive = false
    @State private var showSettings = false
    @Environment(\.rustgramAppearance) private var appearance

    private var searchQuery: String {
        searchText.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var filteredChats: [ChatInfo] {
        let source = showArchive ? model.archivedChats : model.mainChats
        let query = searchQuery
        guard !query.isEmpty else { return source }
        return source.filter { chat in
            chat.title.localizedCaseInsensitiveContains(query)
                || (chat.lastMessage?.localizedCaseInsensitiveContains(query) ?? false)
        }
    }

    private var profileTitle: String {
        guard let me = model.me else { return "R" }
        let name = "\(me.firstName) \(me.lastName)".trimmingCharacters(in: .whitespaces)
        return name.isEmpty ? (me.username.isEmpty ? "R" : me.username) : name
    }

    var body: some View {
        NavigationStack {
            List {
                if !showArchive && searchQuery.isEmpty {
                    Button {
                        model.loadArchivedChats()
                        showArchive = true
                    } label: {
                        HStack {
                            Image(systemName: "archivebox")
                                .foregroundStyle(appearance.palette.accent)
                            Text("Архив")
                            Spacer()
                            let count = model.archivedChats.count
                            if count > 0 {
                                Text("\(count)").foregroundStyle(.secondary)
                            }
                        }
                    }
                    .listRowBackground(appearance.palette.surface)
                }
                if showArchive {
                    Button {
                        showArchive = false
                    } label: {
                        Label("Назад к чатам", systemImage: "chevron.left")
                    }
                    .listRowBackground(appearance.palette.surface)
                }

                if filteredChats.isEmpty {
                    emptyState
                } else {
                    ForEach(filteredChats, id: \.id) { chat in
                        NavigationLink(value: chat) {
                            ChatRow(chat: chat)
                        }
                        .listRowBackground(RustgramConversationRowBackground(isUnread: chat.unreadCount > 0))
                        .listRowSeparator(appearance == .liquidMorph ? .visible : .hidden)
                        .listRowSeparatorTint(appearance.palette.accent.opacity(0.20))
                    }
                    Button {
                        if showArchive { model.loadArchivedChats() } else { model.loadMoreChats() }
                    } label: {
                        HStack {
                            Spacer()
                            Text("Загрузить ещё")
                                .font(.subheadline)
                            Spacer()
                        }
                    }
                    .listRowBackground(appearance.palette.surface)
                }
            }
            .listStyle(.plain)
            .scrollContentBackground(.hidden)
            .background(RustgramBackdrop())
            .navigationTitle(showArchive ? "Архив" : "Чаты")
            .searchable(text: $searchText, prompt: "Поиск")
            .navigationDestination(for: ChatInfo.self) { chat in
                if chat.isForum {
                    TopicListView(model: model, chat: chat)
                } else {
                    ChatView(model: model, chat: chat)
                }
            }
            .rustgramNavigationSurface()
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    Button {
                        showSettings = true
                    } label: {
                        Image(systemName: "slider.horizontal.3")
                            .font(.body.weight(.medium))
                    }
                    .accessibilityLabel("Настройки")
                }
                ToolbarItem(placement: .principal) {
                    Text(showArchive ? "Архив" : "Чаты")
                        .font(.system(.headline, design: appearance.typeDesign).bold())
                }
                ToolbarItem(placement: .topBarTrailing) {
                    Button {
                        showContacts = true
                    } label: {
                        Image(systemName: "square.and.pencil")
                            .font(.body.weight(.medium))
                    }
                    .accessibilityLabel("Новый чат")
                }
                ToolbarItem(placement: .topBarTrailing) {
                    Button {
                        showProfile = true
                    } label: {
                        Avatar(
                            title: profileTitle,
                            photoPath: model.me?.photoPath,
                            size: 30
                        )
                    }
                    .accessibilityLabel("Профиль")
                }
            }
            .sheet(isPresented: $showProfile) {
                NavigationStack {
                    ProfileView(model: model)
                }
            }
            .sheet(isPresented: $showContacts) {
                NavigationStack {
                    ContactsView(model: model)
                }
            }
            .sheet(isPresented: $showSettings) {
                NavigationStack {
                    SettingsView(model: model) {
                        model.loadArchivedChats()
                        showArchive = true
                    }
                }
            }
        }
    }

    @ViewBuilder
    private var emptyState: some View {
        VStack(spacing: 10) {
            Image(systemName: searchQuery.isEmpty ? "bubble.left.and.bubble.right" : "magnifyingglass")
                .font(.system(size: 36))
                .foregroundStyle(appearance.palette.accent)
                .accessibilityHidden(true)
            Text(searchQuery.isEmpty ? (showArchive ? "Архив пуст" : "Пока нет чатов") : "Ничего не найдено")
                .font(.system(.headline, design: appearance.typeDesign))
            Text(searchQuery.isEmpty
                 ? (showArchive ? "Здесь появятся архивированные чаты." : "Отправьте сообщение или дождитесь входящего.")
                 : "Попробуйте изменить запрос.")
                .font(.subheadline)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 40)
        .listRowSeparator(.hidden)
        .listRowBackground(Color.clear)
    }
}

private struct ChatRow: View {
    let chat: ChatInfo
    @Environment(\.rustgramAppearance) private var appearance
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    private var initialsColor: Color {
        let palette: [Color] = [.blue, .green, .orange, .pink, .purple, .teal, .indigo]
        let idx = abs(Int(chat.id % Int64(palette.count)))
        return palette[idx]
    }

    var body: some View {
        HStack(spacing: 12) {
            Avatar(title: chat.title, photoPath: chat.photoPath,
                   size: dynamicTypeSize.isAccessibilitySize ? 40 : 54, tint: initialsColor)
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 4) {
                    Text(chat.title)
                        .font(.system(.body, design: appearance.typeDesign).weight(chat.unreadCount > 0 ? .semibold : .regular))
                        .lineLimit(dynamicTypeSize.isAccessibilitySize ? 3 : 1)
                    if chat.isChannel {
                        Image(systemName: "megaphone.fill")
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                            .accessibilityLabel("Канал")
                    }
                    if chat.isForum {
                        Image(systemName: "bubble.left.and.bubble.right.fill")
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                            .accessibilityLabel("Форум")
                    }
                    Spacer(minLength: 6)
                    if chat.isPinned {
                        Image(systemName: "pin.fill")
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                            .accessibilityLabel("Закреплён")
                    }
                }
                let previewLayout = dynamicTypeSize.isAccessibilitySize
                    ? AnyLayout(VStackLayout(alignment: .leading, spacing: 6))
                    : AnyLayout(HStackLayout(alignment: .top, spacing: 6))
                previewLayout {
                    Text(chat.lastMessage ?? "Нет сообщений")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .lineLimit(2)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    if chat.unreadCount > 0 {
                        RustgramUnreadBadge(count: chat.unreadCount)
                    }
                }
            }
        }
        .padding(.vertical, appearance == .materialYou ? 10 : 6)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }
}

struct Avatar: View {
    let title: String
    var photoPath: String? = nil
    var size: CGFloat = 54
    var tint: Color? = nil

    @Environment(\.rustgramAppearance) private var appearance
    @State private var image: UIImage?

    private var initials: String {
        let parts = title.split(separator: " ").prefix(2).compactMap(\.first)
        let value = parts.map(String.init).joined().uppercased()
        return value.isEmpty ? "?" : value
    }

    var body: some View {
        let palette = appearance.palette
        // Dot держит монохром: ни радуги инициалов, ни красного акцента —
        // иначе слабеет идентичность темы (см. design/visual-audit-pass-2.md).
        let monochrome = appearance == .nothingUi
        let accent = monochrome
            ? palette.tone
            : (appearance == .liquidMorph ? (tint ?? palette.accent) : palette.accent)
        let radius = appearance == .liquidMorph ? size / 2 : min(appearance.cornerRadius, size / 3)
        let shape = RoundedRectangle(cornerRadius: radius)
        Group {
            if let image {
                Image(uiImage: image)
                    .resizable()
                    .scaledToFill()
            } else {
                ZStack {
                    shape
                        .fill(
                            LinearGradient(
                                colors: [accent.opacity(0.17), palette.tone],
                                startPoint: .topLeading,
                                endPoint: .bottomTrailing
                            )
                        )
                    Text(initials)
                        .font(.system(size: max(12, size * 0.34), weight: .semibold, design: appearance.typeDesign))
                        .foregroundStyle(.primary)
                }
            }
        }
        .frame(width: size, height: size)
        .clipShape(shape)
        .overlay(shape.strokeBorder(
            monochrome ? Color.secondary.opacity(0.28) : palette.accent.opacity(0.22),
            lineWidth: 1
        ))
        .accessibilityHidden(true)
        .task(id: photoPath ?? "") {
            guard let photoPath, !photoPath.isEmpty else {
                image = nil
                return
            }
            if let cached = AvatarCache.shared.object(forKey: photoPath as NSString) {
                image = cached
                return
            }
            let loaded = await Task.detached(priority: .utility) {
                UIImage(contentsOfFile: photoPath)
            }.value
            if let loaded {
                AvatarCache.shared.setObject(loaded, forKey: photoPath as NSString)
            }
            image = loaded
        }
    }
}

private enum AvatarCache {
    static let shared: NSCache<NSString, UIImage> = {
        let cache = NSCache<NSString, UIImage>()
        cache.countLimit = 500
        return cache
    }()
}
