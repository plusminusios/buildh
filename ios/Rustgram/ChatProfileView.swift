import SwiftUI

struct ChatProfileView: View {
    @ObservedObject var model: AppModel
    let chat: ChatInfo
    @Environment(\.dismiss) private var dismiss
    @Environment(\.rustgramAppearance) private var appearance
    @State private var showGifts = false

    var body: some View {
        List {
            Section {
                VStack(spacing: 12) {
                    Avatar(title: chat.title, photoPath: chat.photoPath, size: 96)
                    Text(chat.title)
                        .font(.system(.title3, design: appearance.typeDesign).bold())
                        .multilineTextAlignment(.center)
                    if chat.isChannel {
                        Text("Канал")
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                    } else if chat.isForum {
                        Text("Форум")
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                    } else {
                        Text("Чат")
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                    }
                }
                .frame(maxWidth: .infinity)
                .padding(.vertical, 8)
                .listRowBackground(Color.clear)
            }

            Section {
                NavigationLink {
                    GiftsView(model: model, recipientUserId: chat.userId > 0 ? chat.userId : nil)
                } label: {
                    Label("Подарки", systemImage: "gift")
                }
                if chat.userId > 0 {
                    Button {
                        model.openPrivateChat(userId: chat.userId)
                    } label: {
                        Label("Открыть личный чат", systemImage: "message")
                    }
                }
            }

            Section("Информация") {
                LabeledContent("ID чата", value: String(chat.id))
                if chat.userId > 0 {
                    LabeledContent("ID пользователя", value: String(chat.userId))
                }
                if let last = chat.lastMessage, !last.isEmpty {
                    LabeledContent("Последнее сообщение", value: last)
                }
            }
        }
        .scrollContentBackground(.hidden)
        .background(RustgramBackdrop())
        .navigationTitle("Профиль")
        .navigationBarTitleDisplayMode(.inline)
        .rustgramNavigationSurface()
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                Button("Закрыть") { dismiss() }
            }
        }
    }
}
