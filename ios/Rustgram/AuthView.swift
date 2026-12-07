import SwiftUI

struct AuthView: View {
    @ObservedObject var model: AppModel
    @FocusState private var inputFocused: Bool
    @State private var showRecovery = false
    @Environment(\.rustgramAppearance) private var appearance

    private var title: String {
        switch model.authState {
        case .waitPhoneNumber: return "Номер телефона"
        case .waitEmailAddress: return "Электронная почта"
        case .waitEmailCode: return "Код из письма"
        case .waitCode: return "Код из SMS"
        case .waitPassword: return "Пароль Telegram"
        case .waitRegistration: return "Регистрация"
        case .waitTdlibParameters, .waitEncryptionKey: return "Подключение…"
        case .waitPremiumPurchase: return "Нужен Telegram Premium"
        case .loggingOut: return "Выходим из аккаунта…"
        case .closing: return "Завершаем работу…"
        case .ready, .closed, .other: return "Авторизация"
        }
    }

    private var showsInput: Bool {
        switch model.authState {
        case .waitPhoneNumber, .waitEmailAddress, .waitEmailCode,
             .waitCode, .waitPassword, .waitRegistration:
            return true
        default:
            return false
        }
    }

    private var showsRecovery: Bool {
        model.authState == .closed || showRecovery
    }

    private var recoveryMessage: String {
        if model.authState == .closed {
            return "TDLib закрыт. Перезапустите клиент, чтобы подключиться снова."
        }
        return "Подключение занимает слишком много времени. Проверьте интернет и попробуйте ещё раз."
    }

    var body: some View {
        ScrollView {
            authCard
                .frame(maxWidth: 420)
                .frame(maxWidth: .infinity)
                .padding(.horizontal, 20)
                .padding(.vertical, 28)
        }
        .background(RustgramBackdrop())
        .onAppear { inputFocused = showsInput }
        .onChange(of: model.authState) { _ in inputFocused = showsInput }
        .task(id: model.authState) {
            showRecovery = false
            guard model.authState.canGetStuck else { return }
            try? await Task.sleep(nanoseconds: 15_000_000_000)
            guard !Task.isCancelled else { return }
            showRecovery = true
        }
    }

    private var authCard: some View {
        VStack(spacing: 20) {
            Image(systemName: "paperplane.fill")
                .font(.system(size: 34, weight: .semibold))
                .foregroundStyle(appearance.palette.onAccent)
                .frame(width: 72, height: 72)
                .background(appearance.palette.accent, in: RoundedRectangle(cornerRadius: appearance.cornerRadius))
                .accessibilityHidden(true)

            Text("Rustgram")
                .font(.system(.largeTitle, design: appearance.typeDesign).bold())
                .accessibilityAddTraits(.isHeader)

            Text(title)
                .font(.title2)
                .multilineTextAlignment(.center)

            if !model.authHint.isEmpty {
                Text(model.authHint)
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                    .padding(.horizontal)
            }

            if model.authState == .waitPhoneNumber {
                Text(
                    "Неофициальный клиент. Для тестов используйте отдельный аккаунт "
                        + "и стабильный IP: Telegram может ограничить частые входы."
                )
                .font(.caption2)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
                .padding(.horizontal)
            }

            if showsInput {
                Group {
                    if model.authState == .waitPassword {
                        SecureField("Пароль", text: $model.authInput)
                    } else {
                        TextField(
                            model.authState == .waitRegistration
                                ? "Имя Фамилия"
                                : "Введите значение",
                            text: $model.authInput
                        )
                    }
                }
                .textFieldStyle(.roundedBorder)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .textContentType(textContentType)
                .keyboardType(keyboardType)
                .submitLabel(.continue)
                .focused($inputFocused)
                .onSubmit(model.submitAuthorization)
                .disabled(model.isSubmitting)
                .padding(.horizontal)

                Button(action: model.submitAuthorization) {
                    if model.isSubmitting {
                        ProgressView()
                            .frame(maxWidth: .infinity)
                    } else {
                        Text("Продолжить")
                            .frame(maxWidth: .infinity)
                    }
                }
                .buttonStyle(.borderedProminent)
                .disabled(
                    model.isSubmitting
                        || model.authInput.trimmingCharacters(in: .whitespaces).isEmpty
                )
                .padding(.horizontal)
            } else if model.authState != .ready && !showsRecovery {
                ProgressView()
            }

            if showsRecovery {
                VStack(spacing: 12) {
                    Text(recoveryMessage)
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)
                        .padding(.horizontal)

                    if model.authState == .closed {
                        Button("Перезапустить", action: model.restart)
                            .buttonStyle(.borderedProminent)
                    } else {
                        ViewThatFits(in: .horizontal) {
                            HStack(spacing: 12) { recoveryButtons }
                                .fixedSize(horizontal: true, vertical: false)
                            VStack(spacing: 12) { recoveryButtons }
                        }
                    }
                }
            }

        }
        .padding(20)
        .frame(maxWidth: .infinity)
        .background(appearance.palette.surface, in: RoundedRectangle(cornerRadius: appearance.cornerRadius))
    }

    @ViewBuilder
    private var recoveryButtons: some View {
        Button("Повторить", action: model.retryAuthorization)
            .buttonStyle(.bordered)
        Button("Перезапустить", action: model.restart)
            .buttonStyle(.borderedProminent)
    }

    private var textContentType: UITextContentType? {
        switch model.authState {
        case .waitPhoneNumber: return .telephoneNumber
        case .waitEmailAddress: return .emailAddress
        case .waitEmailCode, .waitCode: return .oneTimeCode
        case .waitPassword: return .password
        case .waitRegistration: return .name
        default: return nil
        }
    }

    private var keyboardType: UIKeyboardType {
        switch model.authState {
        case .waitPhoneNumber: return .phonePad
        case .waitCode, .waitEmailCode: return .numberPad
        case .waitEmailAddress: return .emailAddress
        default: return .default
        }
    }
}

private extension AuthState {
    /// Состояния, в которых TDLib может зависнуть без ответа.
    var canGetStuck: Bool {
        switch self {
        case .waitTdlibParameters, .waitEncryptionKey, .closing, .other:
            return true
        default:
            return false
        }
    }
}
