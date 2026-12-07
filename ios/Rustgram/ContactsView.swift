import SwiftUI

struct ContactsView: View {
    @ObservedObject var model: AppModel
    var embeddedInTab: Bool = false
    var onOpenChat: (() -> Void)? = nil
    @Environment(\.dismiss) private var dismiss
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @State private var username = ""

    var body: some View {
        List {
            Section("Найти по username") {
                let layout = dynamicTypeSize.isAccessibilitySize
                    ? AnyLayout(VStackLayout(alignment: .leading)) : AnyLayout(HStackLayout())
                layout {
                    TextField("@username", text: $username)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                    Button("Найти") {
                        let value = username.trimmingCharacters(in: .whitespacesAndNewlines)
                        guard !value.isEmpty else { return }
                        model.searchPublicChat(username: value)
                    }
                }
            }

            Section("Контакты") {
                if model.contacts.isEmpty {
                    Text("Контакты не загружены")
                        .foregroundStyle(.secondary)
                } else {
                    ForEach(model.contacts, id: \.id) { user in
                        Button {
                            model.openPrivateChat(userId: user.id)
                            if let onOpenChat { onOpenChat() } else if !embeddedInTab { dismiss() }
                        } label: {
                            HStack(spacing: 12) {
                                Avatar(title: "\(user.firstName) \(user.lastName)", photoPath: user.photoPath, size: 40)
                                VStack(alignment: .leading) {
                                    Text("\(user.firstName) \(user.lastName)".trimmingCharacters(in: .whitespaces))
                                        .foregroundStyle(.primary)
                                    if !user.username.isEmpty {
                                        Text("@\(user.username)")
                                            .font(.caption)
                                            .foregroundStyle(.secondary)
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        .scrollContentBackground(.hidden)
        .background(RustgramBackdrop())
        .navigationTitle("Новый чат")
        .rustgramNavigationSurface()
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                Button("Закрыть") { dismiss() }
            }
        }
        .onAppear { model.loadContacts() }
    }
}
