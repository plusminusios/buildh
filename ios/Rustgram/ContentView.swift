import SwiftUI

struct ContentView: View {
    @ObservedObject var model: AppModel

    var body: some View {
        Group {
            if model.needsCredentials {
                CredentialsWarning()
            } else if model.authState == .ready {
                ChatListView(model: model)
            } else {
                AuthView(model: model)
            }
        }
        .alert("Ошибка", isPresented: Binding(
            get: { model.alert != nil },
            set: { if !$0 { model.alert = nil } }
        )) {
            Button("OK", role: .cancel) {}
        } message: {
            Text(model.alert ?? "")
        }
    }
}

private struct CredentialsWarning: View {
    @Environment(\.rustgramAppearance) private var appearance

    var body: some View {
        ScrollView {
            VStack(spacing: 12) {
                Image(systemName: "key.fill")
                    .font(.system(size: 28, weight: .semibold))
                    .foregroundStyle(appearance.palette.accent)
                    .frame(width: 56, height: 56)
                    .background(appearance.palette.tone, in: RoundedRectangle(cornerRadius: appearance.cornerRadius))
                    .accessibilityHidden(true)
                Text("Нужны api_id и api_hash")
                    .font(.system(.headline, design: appearance.typeDesign))
                    .accessibilityAddTraits(.isHeader)
                Text("Создайте Telegram-Config.plist с ключами API, полученными на my.telegram.org, и добавьте файл в target приложения.")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            }
            .multilineTextAlignment(.center)
            .padding(24)
            .frame(maxWidth: 420)
            .background(appearance.palette.surface, in: RoundedRectangle(cornerRadius: appearance.cornerRadius))
            .frame(maxWidth: .infinity)
            .padding(20)
        }
        .background(RustgramBackdrop())
    }
}
