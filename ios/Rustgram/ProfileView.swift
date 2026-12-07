import PhotosUI
import SwiftUI

/// Экран своего профиля: просмотр, редактирование имени/username и фото.
struct ProfileView: View {
    @ObservedObject var model: AppModel

    @Environment(\.dismiss) private var dismiss
    @State private var confirmLogout = false
    @State private var isEditing = false
    @State private var firstName = ""
    @State private var lastName = ""
    @State private var username = ""
    @State private var bio = ""
    @State private var photoItem: PhotosPickerItem?
    @State private var isUpdatingPhoto = false

    private var displayName: String {
        guard let me = model.me else { return "Профиль" }
        let name = "\(me.firstName) \(me.lastName)"
            .trimmingCharacters(in: .whitespacesAndNewlines)
        if !name.isEmpty { return name }
        return me.username.isEmpty ? "Без имени" : me.username
    }

    var body: some View {
        Form {
            Section {
                VStack(spacing: 12) {
                    Avatar(
                        title: displayName,
                        photoPath: model.me?.photoPath,
                        size: 96
                    )

                    if isEditing {
                        PhotosPicker(selection: $photoItem, matching: .images) {
                            Label(
                                isUpdatingPhoto ? "Обновление..." : "Изменить фото",
                                systemImage: "camera"
                            )
                        }
                        .disabled(isUpdatingPhoto)
                    }
                }
                .frame(maxWidth: .infinity)
                .padding(.vertical, 8)
                .listRowBackground(Color.clear)
            }

            Section("Аккаунт") {
                if isEditing {
                    TextField("Имя", text: $firstName)
                        .textContentType(.givenName)
                    TextField("Фамилия", text: $lastName)
                        .textContentType(.familyName)
                    TextField("Username (без @)", text: $username)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                    TextField("О себе", text: $bio, axis: .vertical)
                        .lineLimit(2...4)
                } else {
                    LabeledContent("Имя", value: displayName)
                    if let username = model.me?.username, !username.isEmpty {
                        LabeledContent("Username", value: "@\(username)")
                    } else {
                        LabeledContent("Username", value: "не задан")
                    }
                    if let phone = model.me?.phoneNumber, !phone.isEmpty {
                        LabeledContent("Телефон", value: phone)
                    }
                    let bioText = model.me?.bio ?? ""
                    if !bioText.isEmpty {
                        LabeledContent("О себе", value: bioText)
                    }
                    if let id = model.me?.id {
                        LabeledContent("ID", value: String(id))
                    }
                }
            }

            if isEditing {
                Section {
                    Button("Сохранить") {
                        model.updateProfileName(firstName: firstName, lastName: lastName)
                        model.updateUsername(username)
                        model.updateBio(bio)
                        isEditing = false
                    }
                    .disabled(firstName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)

                    Button("Отмена", role: .cancel) {
                        loadFromModel()
                        isEditing = false
                    }
                }
            }

            Section {
                NavigationLink {
                    GiftsView(model: model)
                } label: {
                    Label("Подарки", systemImage: "gift")
                }
            }

            Section {
                Button("Выйти из аккаунта", role: .destructive) {
                    confirmLogout = true
                }
            } footer: {
                Text("Завершится только эта сессия. Остальные устройства останутся в аккаунте.")
            }
        }
        .scrollContentBackground(.hidden)
        .background(RustgramBackdrop())
        .navigationTitle("Профиль")
        .navigationBarTitleDisplayMode(.inline)
        .rustgramNavigationSurface()
        .toolbar {
            ToolbarItem(placement: .topBarLeading) {
                Button(isEditing ? "Готово" : "Изм.") {
                    if isEditing {
                        loadFromModel()
                    } else {
                        loadFromModel()
                    }
                    isEditing.toggle()
                }
            }
            ToolbarItem(placement: .topBarTrailing) {
                Button("Закрыть") { dismiss() }
            }
        }
        .onAppear {
            loadFromModel()
            model.refreshProfile()
        }
        .onChange(of: model.me?.id) { _ in
            if !isEditing { loadFromModel() }
        }
        .onChange(of: photoItem) { item in
            guard let item else { return }
            loadPhoto(item)
        }
        .confirmationDialog(
            "Выйти из аккаунта?",
            isPresented: $confirmLogout,
            titleVisibility: .visible
        ) {
            Button("Выйти", role: .destructive) {
                model.logout()
                dismiss()
            }
            Button("Отмена", role: .cancel) {}
        }
    }

    private func loadFromModel() {
        firstName = model.me?.firstName ?? ""
        lastName = model.me?.lastName ?? ""
        username = model.me?.username ?? ""
        bio = model.me?.bio ?? ""
    }

    private func loadPhoto(_ item: PhotosPickerItem) {
        isUpdatingPhoto = true
        Task { @MainActor in
            defer {
                isUpdatingPhoto = false
                photoItem = nil
            }
            do {
                guard let data = try await item.loadTransferable(type: Data.self) else {
                    model.alert = "Не удалось прочитать фото."
                    return
                }
                model.updateProfilePhoto(data: data)
            } catch {
                model.alert = "Не удалось загрузить фото: \(error.localizedDescription)"
            }
        }
    }
}
