import SwiftUI

/// Список топиков форум-группы. Открывается вместо общего чата,
/// чтобы сообщения разных тем не смешивались.
struct TopicListView: View {
    @ObservedObject var model: AppModel
    let chat: ChatInfo
    @Environment(\.rustgramAppearance) private var appearance

    var body: some View {
        List {
            if model.topics.isEmpty {
                loadingState
            } else {
                ForEach(model.topics, id: \.id) { topic in
                    NavigationLink {
                        ChatView(model: model, chat: chat, topic: topic)
                    } label: {
                        TopicRow(topic: topic)
                    }
                    .listRowBackground(RustgramConversationRowBackground(isUnread: topic.unreadCount > 0))
                    .listRowSeparator(appearance == .liquidmorph ? .visible : .hidden)
                }
                if model.hasMoreTopics {
                    HStack {
                        Spacer()
                        ProgressView()
                        Spacer()
                    }
                    .listRowSeparator(.hidden)
                    .listRowBackground(Color.clear)
                    .onAppear { model.loadMoreTopics() }
                }
            }
        }
        .listStyle(.plain)
        .scrollContentBackground(.hidden)
        .background(RustgramBackdrop())
        .navigationTitle(chat.title)
        .navigationBarTitleDisplayMode(.inline)
        .rustgramNavigationSurface()
        .onAppear { model.openTopics(for: chat) }
    }

    private var loadingState: some View {
        VStack(spacing: 10) {
            if model.hasMoreTopics {
                ProgressView()
                Text("Загрузка тем…")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            } else {
                Image(systemName: "bubble.left.and.bubble.right")
                    .font(.system(size: 36))
                    .foregroundStyle(appearance.palette.accent)
                    .accessibilityHidden(true)
                Text("В этой группе пока нет тем")
                    .font(.system(.headline, design: appearance.typeDesign))
            }
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 40)
        .listRowSeparator(.hidden)
        .listRowBackground(Color.clear)
    }
}

private struct TopicRow: View {
    let topic: TopicInfo
    @Environment(\.rustgramAppearance) private var appearance
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    var body: some View {
        HStack(spacing: 12) {
            ZStack {
                RoundedRectangle(cornerRadius: appearance.cornerRadius)
                    .fill(appearance.palette.tone)
                Image(systemName: topic.isClosed ? "lock.fill" : "bubble.left.fill")
                    .font(.system(size: 17, weight: .semibold))
                    .foregroundStyle(appearance.palette.accent)
                    .accessibilityLabel("Тема закрыта")
                    .accessibilityHidden(!topic.isClosed)
            }
            .frame(width: 42, height: 42)

            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 6) {
                    Text(topic.name)
                        .font(.system(.body, design: appearance.typeDesign))
                        .fontWeight(topic.unreadCount > 0 ? .bold : .regular)
                        .lineLimit(dynamicTypeSize.isAccessibilitySize ? 3 : 1)
                    if topic.isPinned {
                        Image(systemName: "pin.fill")
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                            .accessibilityLabel("Закреплена")
                    }
                    Spacer()
                }
                let previewLayout = dynamicTypeSize.isAccessibilitySize
                    ? AnyLayout(VStackLayout(alignment: .leading, spacing: 6))
                    : AnyLayout(HStackLayout(alignment: .top, spacing: 6))
                previewLayout {
                    Text(topic.lastMessage ?? "Нет сообщений")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .lineLimit(dynamicTypeSize.isAccessibilitySize ? 2 : 1)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    if topic.unreadCount > 0 {
                        RustgramUnreadBadge(count: topic.unreadCount)
                    }
                }
            }
        }
        .padding(.vertical, 4)
        .accessibilityElement(children: .combine)
    }
}
