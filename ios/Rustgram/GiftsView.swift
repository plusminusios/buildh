import SwiftUI

struct GiftsView: View {
    @ObservedObject var model: AppModel
    var recipientUserId: Int64? = nil
    @State private var selected: GiftInfo?
    @State private var tab: GiftTab = .available
    @Environment(\.rustgramAppearance) private var appearance

    private let columns = [GridItem(.adaptive(minimum: 96), spacing: 12)]

    enum GiftTab: String, CaseIterable, Identifiable {
        case available = "Магазин"
        case mine = "Мои"
        var id: String { rawValue }
    }

    var body: some View {
        VStack(spacing: 0) {
            Picker("", selection: $tab) {
                ForEach(GiftTab.allCases) { t in
                    Text(t.rawValue).tag(t)
                }
            }
            .pickerStyle(.segmented)
            .padding()

            ScrollView {
                if tab == .available {
                    availableGrid
                } else {
                    receivedList
                }
            }
        }
        .background(RustgramBackdrop())
        .navigationTitle("Подарки")
        .rustgramNavigationSurface()
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                Button {
                    model.loadGifts()
                    model.loadReceivedGifts()
                } label: {
                    Image(systemName: "arrow.clockwise")
                }
                .accessibilityLabel("Обновить подарки")
            }
        }
        .sheet(item: $selected) { gift in
            GiftDetailView(model: model, gift: gift, initialUserId: recipientUserId)
        }
        .onAppear {
            model.loadGifts()
            model.loadReceivedGifts()
        }
    }

    @ViewBuilder
    private var availableGrid: some View {
        if model.gifts.isEmpty {
            VStack(spacing: 12) {
                Image(systemName: "gift.fill")
                    .font(.system(size: 44))
                    .foregroundStyle(appearance.palette.accent)
                Text("Подарки не загружены")
                    .font(.headline)
                Button("Загрузить") { model.loadGifts() }
                    .buttonStyle(.borderedProminent)
            }
            .frame(maxWidth: .infinity)
            .padding(.top, 60)
        } else {
            LazyVGrid(columns: columns, spacing: 14) {
                ForEach(model.gifts, id: \.id) { gift in
                    Button {
                        selected = gift
                    } label: {
                        VStack(spacing: 8) {
                            ZStack(alignment: .topTrailing) {
                                RoundedRectangle(cornerRadius: appearance.cornerRadius)
                                    .fill(appearance.palette.tone)
                                    .frame(height: 96)
                                    .overlay(
                                        Image(systemName: gift.isNft ? "sparkles.rectangle.stack.fill" : "gift.fill")
                                            .font(.system(size: 34))
                                            .foregroundStyle(appearance.palette.accent)
                                    )
                                if gift.isNft {
                                    Text("NFT")
                                        .font(.caption2.bold())
                                        .padding(.horizontal, 6)
                                        .padding(.vertical, 3)
                                        .background(appearance.palette.surface, in: Capsule())
                                        .padding(6)
                                }
                            }
                            Text(gift.title.isEmpty ? "Подарок" : gift.title)
                                .font(.caption)
                                .lineLimit(2)
                                .multilineTextAlignment(.center)
                                .foregroundStyle(.primary)
                            Text("⭐️ \(gift.starCount)")
                                .font(.caption2)
                                .foregroundStyle(.secondary)
                        }
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding()
        }
    }

    @ViewBuilder
    private var receivedList: some View {
        if model.receivedGifts.isEmpty {
            VStack(spacing: 12) {
                Image(systemName: "sparkles")
                    .font(.system(size: 44))
                    .foregroundStyle(appearance.palette.accent)
                Text("Нет полученных подарков")
                    .font(.headline)
                Text("Здесь появятся ваши подарки и NFT.")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                Button("Загрузить") { model.loadReceivedGifts() }
                    .buttonStyle(.borderedProminent)
            }
            .frame(maxWidth: .infinity)
            .padding(.top, 60)
        } else {
            LazyVStack(spacing: 10) {
                ForEach(Array(model.receivedGifts.enumerated()), id: \.offset) { _, gift in
                    HStack(spacing: 12) {
                        ZStack {
                            RoundedRectangle(cornerRadius: appearance.cornerRadius)
                                .fill(appearance.palette.tone)
                                .frame(width: 56, height: 56)
                            Image(systemName: gift.isUpgraded ? "sparkles.rectangle.stack.fill" : "gift.fill")
                                .foregroundStyle(appearance.palette.accent)
                        }
                        VStack(alignment: .leading, spacing: 4) {
                            HStack {
                                Text(gift.title)
                                    .font(.body)
                                    .lineLimit(1)
                                if gift.isUpgraded {
                                    Text("NFT")
                                        .font(.caption2.bold())
                                        .padding(.horizontal, 6)
                                        .padding(.vertical, 2)
                                        .background(appearance.palette.tone, in: Capsule())
                                }
                            }
                            if !gift.senderName.isEmpty {
                                Text("От: \(gift.senderName)")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                        }
                        Spacer()
                        if gift.isSaved {
                            Image(systemName: "bookmark.fill")
                                .foregroundStyle(.secondary)
                        }
                    }
                    .padding(.horizontal)
                    .padding(.vertical, 6)
                }
            }
            .padding(.vertical)
        }
    }
}

private struct GiftDetailView: View {
    @ObservedObject var model: AppModel
    let gift: GiftInfo
    var initialUserId: Int64? = nil
    @Environment(\.dismiss) private var dismiss
    @Environment(\.rustgramAppearance) private var appearance
    @State private var userIdText = ""
    @State private var showContacts = false

    var body: some View {
        NavigationStack {
            VStack(spacing: 16) {
                RoundedRectangle(cornerRadius: appearance.cornerRadius)
                    .fill(appearance.palette.tone)
                    .frame(width: 140, height: 140)
                    .overlay(
                        Image(systemName: gift.isNft ? "sparkles.rectangle.stack.fill" : "gift.fill")
                            .font(.system(size: 56))
                            .foregroundStyle(appearance.palette.accent)
                    )

                Text(gift.title.isEmpty ? "Подарок" : gift.title)
                    .font(.system(.title3, design: appearance.typeDesign).bold())
                Text("⭐️ \(gift.starCount)")
                    .foregroundStyle(.secondary)
                if gift.isNft {
                    Text("Уникальный / NFT")
                        .font(.caption.bold())
                        .padding(.horizontal, 10)
                        .padding(.vertical, 6)
                        .background(appearance.palette.tone, in: Capsule())
                }

                VStack(alignment: .leading, spacing: 8) {
                    Text("Получатель")
                        .font(.footnote)
                        .foregroundStyle(.secondary)

                    if !model.contacts.isEmpty {
                        Menu("Выбрать из контактов") {
                            ForEach(model.contacts, id: \.id) { user in
                                Button("\(user.firstName) \(user.lastName)".trimmingCharacters(in: .whitespaces)) {
                                    userIdText = String(user.id)
                                }
                            }
                        }
                    } else {
                        Button("Загрузить контакты") { model.loadContacts() }
                    }

                    TextField("ID пользователя", text: $userIdText)
                        .keyboardType(.numberPad)
                        .textFieldStyle(.roundedBorder)

                    Button("Отправить подарок") {
                        guard let id = Int64(userIdText.trimmingCharacters(in: .whitespacesAndNewlines)), id > 0 else {
                            model.alert = "Введите корректный ID пользователя."
                            return
                        }
                        model.sendGift(giftId: gift.id, userId: id)
                        dismiss()
                    }
                    .buttonStyle(.borderedProminent)
                    .disabled(userIdText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
                .padding()
                .background(appearance.palette.surface, in: RoundedRectangle(cornerRadius: appearance.cornerRadius))

                Spacer()
            }
            .padding()
            .background(RustgramBackdrop())
            .navigationTitle("Подарок")
            .navigationBarTitleDisplayMode(.inline)
            .rustgramNavigationSurface()
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button("Закрыть") { dismiss() }
                }
            }
            .onAppear {
                model.loadContacts()
                if let initialUserId, initialUserId > 0, userIdText.isEmpty {
                    userIdText = String(initialUserId)
                }
            }
        }
    }
}

extension GiftInfo: Identifiable {}
