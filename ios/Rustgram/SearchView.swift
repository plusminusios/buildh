import SwiftUI

struct SearchView: View {
    @ObservedObject var model: AppModel
    @State private var query = ""
    @AppStorage("liquidGlassEnabled") private var liquidGlassEnabled = true

    private var localResults: [ChatInfo] {
        let value = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !value.isEmpty else { return [] }
        return model.chats.filter {
            $0.title.localizedCaseInsensitiveContains(value)
                || ($0.lastMessage?.localizedCaseInsensitiveContains(value) ?? false)
        }
    }

    var body: some View {
        List {
            if !localResults.isEmpty {
                Section("Чаты") {
                    ForEach(localResults, id: \.id) { chat in
                        NavigationLink {
                            destination(chat)
                        } label: {
                            searchRow(chat)
                        }
                        .glassRow(material: false, radius: 18)
                    }
                }
            }

            if let result = model.searchResultChat,
               !localResults.contains(where: { $0.id == result.id }) {
                Section("Глобальный поиск") {
                    NavigationLink {
                        destination(result)
                    } label: {
                        searchRow(result)
                    }
                    .glassRow(material: false, radius: 18)
                }
            }

            if query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                VStack(spacing: 10) {
                    Image(systemName: "magnifyingglass")
                        .font(.system(size: 36))
                        .foregroundStyle(.secondary)
                    Text("Поиск").font(.headline)
                    Text("Найдите чат или введите точный @username.")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)
                }
                .frame(maxWidth: .infinity)
                .padding(.vertical, 42)
                .padding(.horizontal, 20)
                .glassCard(radius: 24)
                .listRowBackground(Color.clear)
                .listRowSeparator(.hidden)
            }
        }
        .listStyle(.plain)
        .navigationTitle("Поиск")
        .searchable(text: $query, prompt: "Чаты и @username")
        .onSubmit(of: .search) {
            let value = query.trimmingCharacters(in: .whitespacesAndNewlines)
            if value.hasPrefix("@") || !value.contains(" ") {
                model.searchPublicChat(username: value)
            }
        }
        .glassScreen()
    }

    @ViewBuilder
    private func destination(_ chat: ChatInfo) -> some View {
        if chat.isForum {
            TopicListView(model: model, chat: chat)
        } else {
            ChatView(model: model, chat: chat)
        }
    }

    private func searchRow(_ chat: ChatInfo) -> some View {
        HStack(spacing: 12) {
            Avatar(title: chat.title, photoPath: chat.photoPath, size: 46)
            VStack(alignment: .leading, spacing: 3) {
                Text(chat.title).foregroundStyle(.primary).lineLimit(1)
                Text(chat.lastMessage ?? (chat.userId > 0 ? "Пользователь" : "Чат"))
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
        }
    }
}
