import AVKit
import PhotosUI
import SwiftUI
import UIKit
import UniformTypeIdentifiers

private struct PickedImageData: Transferable {
    let data: Data

    static var transferRepresentation: some TransferRepresentation {
        DataRepresentation(importedContentType: .image) { data in
            PickedImageData(data: data)
        }
    }
}

private struct PickedFile: Transferable {
    let url: URL

    static var transferRepresentation: some TransferRepresentation {
        FileRepresentation(importedContentType: .data) { received in
            let temp = FileManager.default.temporaryDirectory
                .appendingPathComponent("rg-pick-\(UUID().uuidString)-\(received.file.lastPathComponent)")
            try? FileManager.default.removeItem(at: temp)
            try FileManager.default.copyItem(at: received.file, to: temp)
            return PickedFile(url: temp)
        }
    }
}

struct ChatView: View {
    @ObservedObject var model: AppModel
    let chat: ChatInfo
    var topic: TopicInfo? = nil

    @State private var photoItem: PhotosPickerItem?
    @State private var videoItem: PhotosPickerItem?
    @State private var showPhotoPicker = false
    @State private var showVideoPicker = false
    @State private var showFileImporter = false
    @State private var isLoadingAttachment = false
    @State private var historyArmed = false
    @State private var showProfile = false
    @Environment(\.rustgramAppearance) private var appearance
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    private var title: String {
        topic?.name ?? chat.title
    }

    /// Подзаголовок присутствия собеседника личного чата.
    private var presenceText: String {
        switch chat.presence {
        case "online": return "в сети"
        case "recently": return "был(а) недавно"
        case "lastWeek": return "заходил(а) на этой неделе"
        case "lastMonth": return "заходил(а) в этом месяце"
        case "offline": return "не в сети"
        default: return "чат"
        }
    }

    /// Версия подзаголовка для VoiceOver.
    private var presenceAccessibility: String {
        if chat.userId > 0 { return presenceText }
        return chat.isChannel ? "канал" : (chat.isForum ? "форум" : "чат")
    }

    private func composeActionBar(title: String, text: String, onCancel: @escaping () -> Void) -> some View {
        HStack(spacing: 8) {
            Rectangle()
                .fill(appearance.palette.accent)
                .frame(width: 3, height: 26)
                .cornerRadius(2)
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(.caption)
                    .foregroundStyle(appearance.palette.accent)
                Text(text)
                    .font(.caption2)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
            Spacer()
            Button(action: onCancel) {
                Image(systemName: "xmark.circle.fill")
                    .foregroundStyle(.secondary)
                    .frame(width: 44, height: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Отменить")
        }
        .padding(.horizontal, 12)
    }

    private var panel: AnyShapeStyle {
        appearance.panelStyle(reduceTransparency: reduceTransparency)
    }

    private var canSend: Bool {
        !model.messageInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    @State private var showSearch = false

    var body: some View {
        VStack(spacing: 0) {
            if let pinned = model.pinnedMessage {
                HStack(spacing: 8) {
                    RoundedRectangle(cornerRadius: 2)
                        .fill(appearance.palette.accent)
                        .frame(width: 3, height: 28)
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Закреплённое сообщение")
                            .font(.caption2.weight(.semibold))
                            .foregroundStyle(appearance.palette.accent)
                        Text(pinned.text)
                            .font(.caption)
                            .lineLimit(1)
                            .foregroundStyle(.secondary)
                    }
                    Spacer()
                    Image(systemName: "pin.fill")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
                .background(panel)
            }

            if showSearch {
                let layout = dynamicTypeSize.isAccessibilitySize
                    ? AnyLayout(VStackLayout(alignment: .leading)) : AnyLayout(HStackLayout())
                layout {
                    TextField("Поиск в чате", text: $model.searchQuery)
                        .textFieldStyle(.roundedBorder)
                        .onSubmit { model.searchMessages() }
                    Button("Найти") { model.searchMessages() }
                    Button("Сброс") { model.clearSearch(); showSearch = false }
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 6)
                .background(panel)

                if !model.searchResults.isEmpty {
                    List(model.searchResults, id: \.id) { msg in
                        VStack(alignment: .leading, spacing: 2) {
                            Text(msg.senderName.isEmpty ? "Сообщение" : msg.senderName)
                                .font(.caption)
                                .foregroundStyle(.secondary)
                            Text(msg.text).lineLimit(2)
                        }
                        .listRowBackground(appearance.palette.surface)
                    }
                    .scrollContentBackground(.hidden)
                    .frame(maxHeight: 180)
                }
            }
            ScrollViewReader { proxy in
                List {
                    if !model.messages.isEmpty {
                        historyHeader
                    }

                    if model.messages.isEmpty {
                        emptyState
                    } else {
                        ForEach(model.messages, id: \.id) { message in
                            let lastRead = model.activeChat?.lastReadOutboxMessageId ?? chat.lastReadOutboxMessageId
                            let isRead = message.isOutgoing && message.id > 0 && message.id <= lastRead
                            MessageBubble(message: message, isRead: isRead)
                                .id(message.id)
                                .listRowSeparator(.hidden)
                                .listRowBackground(Color.clear)
                                .contextMenu {
                                    Button { model.beginReply(message) } label: {
                                        Label("Ответить", systemImage: "arrowshape.turn.up.left")
                                    }
                                    Button {
                                        UIPasteboard.general.string = message.text
                                    } label: {
                                        Label("Копировать", systemImage: "doc.on.doc")
                                    }
                                    if message.isOutgoing && message.kind == .text {
                                        Button { model.beginEdit(message) } label: {
                                            Label("Изменить", systemImage: "pencil")
                                        }
                                    }
                                    Menu("Реакция") {
                                        ForEach(["👍", "❤️", "🔥", "😂", "😮", "😢"], id: \.self) { emoji in
                                            Button(emoji) {
                                                model.toggleReaction(emoji, for: message)
                                            }
                                            .accessibilityLabel("Поставить реакцию \(emoji)")
                                        }
                                    }
                                    // Пункты меню, добавленные плагинами exteraGram
                                    // (MenuItemType.MESSAGE_CONTEXT_MENU).
                                    if !model.pluginMessageMenuItems.isEmpty {
                                        Divider()
                                        ForEach(model.pluginMessageMenuItems, id: \.itemId) { item in
                                            Button {
                                                model.invokePluginMenuItem(item, message: message)
                                            } label: {
                                                Label(item.text, systemImage: "puzzlepiece.extension")
                                            }
                                        }
                                    }
                                    Button(role: .destructive) {
                                        model.deleteMessage(message, revoke: true)
                                    } label: {
                                        Label("Удалить", systemImage: "trash")
                                    }
                                }
                                .onAppear {
                                    // Первая строка видна только когда список
                                    // прокручен вверх — догружаем историю.
                                    guard historyArmed,
                                          message.id == model.messages.first?.id
                                    else { return }
                                    model.loadMoreMessages()
                                }
                        }
                    }
                }
                .listStyle(.plain)
                .scrollContentBackground(.hidden)
                .scrollDismissesKeyboard(.interactively)
                .onAppear {
                    model.selectChat(chat, topic: topic)
                    scrollToLast(proxy, animated: false)
                    // Не даём списку догрузить историю, пока он ещё
                    // прокручивается к последнему сообщению.
                    DispatchQueue.main.asyncAfter(deadline: .now() + 0.6) {
                        historyArmed = true
                    }
                }
                .onChange(of: model.messages.last?.id) { _ in
                    // При подгрузке старых сообщений последний id не меняется,
                    // поэтому вверх не прыгаем.
                    scrollToLast(proxy, animated: true)
                }
                .onChange(of: model.activeChat?.id) { _ in
                    scrollToLast(proxy, animated: false)
                }
            }

            composer
        }
        .background(RustgramBackdrop())
        .navigationTitle(title)
        .navigationBarTitleDisplayMode(.inline)
        .rustgramNavigationSurface()
        .toolbar {
            ToolbarItem(placement: .principal) {
                Button {
                    showProfile = true
                } label: {
                    HStack(spacing: 8) {
                        Avatar(title: title, photoPath: chat.photoPath, size: 30)
                        VStack(alignment: .leading, spacing: 1) {
                            Text(title)
                                .font(.system(.headline, design: appearance.typeDesign))
                                .foregroundStyle(.primary)
                                .lineLimit(1)
                            // Присутствие — реальные данные TDLib (userStatus*),
                            // без выдуманных статусов.
                            if chat.userId > 0 {
                                Text(presenceText)
                                    .font(.caption2)
                                    .foregroundStyle(chat.presence == "online"
                                        ? AnyShapeStyle(appearance.palette.accent)
                                        : AnyShapeStyle(Color.secondary))
                            } else {
                                Text(chat.isChannel ? "канал" : (chat.isForum ? "форум" : "чат"))
                                    .font(.caption2)
                                    .foregroundStyle(.secondary)
                            }
                        }
                    }
                }
                .buttonStyle(.plain)
                .accessibilityHint("Открывает профиль чата")
                .accessibilityLabel("\(title), \(presenceAccessibility)")
            }
            ToolbarItem(placement: .topBarTrailing) {
                Button {
                    showSearch.toggle()
                    if !showSearch { model.clearSearch() }
                } label: {
                    Image(systemName: "magnifyingglass")
                }
                .accessibilityLabel("Поиск в чате")
            }
            // Действия чата, добавленные плагинами (CHAT_ACTION_MENU).
            if !model.pluginChatMenuItems.isEmpty {
                ToolbarItem(placement: .topBarTrailing) {
                    Menu {
                        ForEach(model.pluginChatMenuItems, id: \.itemId) { item in
                            Button {
                                model.invokePluginMenuItem(item, message: nil)
                            } label: {
                                Label(item.text, systemImage: "puzzlepiece.extension")
                            }
                        }
                    } label: {
                        Image(systemName: "ellipsis.circle")
                    }
                    .accessibilityLabel("Действия плагинов")
                }
            }
        }
        .sheet(isPresented: $showProfile) {
            NavigationStack {
                ChatProfileView(model: model, chat: model.activeChat ?? chat)
            }
        }
        .onDisappear { model.closeChat() }
        .photosPicker(
            isPresented: $showPhotoPicker,
            selection: $photoItem,
            matching: .images
        )
        .photosPicker(
            isPresented: $showVideoPicker,
            selection: $videoItem,
            matching: .videos
        )
        .fileImporter(
            isPresented: $showFileImporter,
            allowedContentTypes: [.item],
            allowsMultipleSelection: false
        ) { result in
            switch result {
            case let .success(urls):
                guard let url = urls.first else { return }
                model.sendDocument(at: url)
            case let .failure(error):
                model.alert = "Не удалось выбрать файл: \(error.localizedDescription)"
            }
        }
        .onChange(of: photoItem) { item in
            guard let item else { return }
            loadPhoto(item)
        }
        .onChange(of: videoItem) { item in
            guard let item else { return }
            loadVideo(item)
        }
    }

    private var composer: some View {
        let palette = appearance.palette
        let fieldShape = RoundedRectangle(cornerRadius: appearance.cornerRadius)
        let sendShape = RoundedRectangle(cornerRadius: appearance == .materialYou ? 12 : appearance.cornerRadius)
        let isEditing = model.editingMessage != nil

        return VStack(spacing: 0) {
            VStack(spacing: 0) {
                if let reply = model.replyToMessage {
                    composeActionBar(
                        title: "Ответ на \(reply.senderName.isEmpty ? "сообщение" : reply.senderName)",
                        text: reply.text
                    ) {
                        model.replyToMessage = nil
                    }
                    .transition(.opacity)
                }
                if let editing = model.editingMessage {
                    composeActionBar(title: "Редактирование", text: editing.text) {
                        model.editingMessage = nil
                        model.messageInput = ""
                    }
                    .transition(.opacity)
                }
            }
            .animation(reduceMotion ? nil : appearance.pressAnimation, value: model.replyToMessage?.id)
            .animation(reduceMotion ? nil : appearance.pressAnimation, value: model.editingMessage?.id)

            HStack(alignment: .bottom, spacing: 8) {
                if isLoadingAttachment {
                    ProgressView()
                        .frame(width: 44, height: 44)
                        .accessibilityLabel("Загрузка вложения")
                } else {
                    Menu {
                        Button { showPhotoPicker = true } label: { Label("Фото", systemImage: "photo") }
                        Button { showVideoPicker = true } label: { Label("Видео", systemImage: "video") }
                        Button { showFileImporter = true } label: { Label("Файл", systemImage: "doc") }
                    } label: {
                        Image(systemName: "paperclip")
                            .font(.body.weight(.semibold))
                            .frame(width: 44, height: 44)
                            .foregroundStyle(palette.accent)
                            .background(palette.tone, in: fieldShape)
                    }
                    .accessibilityLabel("Прикрепить")
                }

                TextField("Сообщение", text: $model.messageInput, axis: .vertical)
                    .lineLimit(1...6)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 8)
                    .frame(minHeight: 44)
                    .background(palette.surface, in: fieldShape)
                    .overlay { fieldShape.strokeBorder(palette.accent.opacity(0.28)) }

                Button(action: model.sendMessage) {
                    Image(systemName: isEditing ? "checkmark" : "arrow.up")
                        .font(.body.weight(.bold))
                        .foregroundStyle(canSend ? palette.onAccent : Color.secondary)
                        .frame(width: 44, height: 44)
                        .background(canSend ? palette.accent : palette.tone, in: sendShape)
                }
                .buttonStyle(RustgramPressStyle())
                .disabled(!canSend)
                .accessibilityLabel(isEditing ? "Сохранить" : "Отправить")
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
        }
        .background(panel)
    }

    private func loadPhoto(_ item: PhotosPickerItem) {
        isLoadingAttachment = true
        Task { @MainActor in
            defer {
                isLoadingAttachment = false
                photoItem = nil
            }
            do {
                if let picked = try await item.loadTransferable(type: PickedImageData.self) {
                    model.sendPhoto(data: picked.data)
                    return
                }
                // Fallback: some providers expose file data instead of image data.
                if let file = try await item.loadTransferable(type: PickedFile.self) {
                    defer { try? FileManager.default.removeItem(at: file.url) }
                    let data = try Data(contentsOf: file.url)
                    model.sendPhoto(data: data)
                    return
                }
                model.alert = "Не удалось прочитать фото из галереи."
            } catch {
                model.alert = "Не удалось загрузить фото: \(error.localizedDescription)"
            }
        }
    }

    private func loadVideo(_ item: PhotosPickerItem) {
        isLoadingAttachment = true
        Task { @MainActor in
            defer {
                isLoadingAttachment = false
                videoItem = nil
            }
            do {
                // Prefer file representation to avoid loading large videos into memory.
                if let file = try await item.loadTransferable(type: PickedFile.self) {
                    let ext = file.url.pathExtension.isEmpty
                        ? (item.supportedContentTypes.first?.preferredFilenameExtension ?? "mov")
                        : file.url.pathExtension
                    model.sendVideoFile(at: file.url, fileExtension: ext)
                    return
                }
                guard let data = try await item.loadTransferable(type: Data.self) else {
                    model.alert = "Не удалось прочитать видео из галереи."
                    return
                }
                let fileExtension = item.supportedContentTypes
                    .first?
                    .preferredFilenameExtension ?? "mov"
                model.sendVideo(data: data, fileExtension: fileExtension)
            } catch {
                model.alert = "Не удалось загрузить видео: \(error.localizedDescription)"
            }
        }
    }

    private func scrollToLast(_ proxy: ScrollViewProxy, animated: Bool) {
        guard let last = model.messages.last?.id else { return }
        if animated && !reduceMotion {
            withAnimation { proxy.scrollTo(last, anchor: .bottom) }
        } else {
            proxy.scrollTo(last, anchor: .bottom)
        }
    }

    @ViewBuilder
    private var historyHeader: some View {
        if model.isLoadingHistory {
            HStack {
                Spacer()
                ProgressView()
                Spacer()
            }
            .padding(.vertical, 6)
            .listRowSeparator(.hidden)
            .listRowBackground(Color.clear)
        } else if !model.hasMoreHistory {
            Text("Начало истории")
                .font(.caption)
                .foregroundStyle(.secondary)
                .frame(maxWidth: .infinity)
                .padding(.vertical, 6)
                .listRowSeparator(.hidden)
                .listRowBackground(Color.clear)
        }
    }

    private var emptyState: some View {
        VStack(spacing: 10) {
            Image(systemName: "bubble.left.and.bubble.right")
                .font(.system(size: 36))
                .foregroundStyle(appearance.palette.accent)
                .accessibilityHidden(true)
            Text("Сообщений пока нет")
                .font(.system(.headline, design: appearance.typeDesign))
            Text("Напишите первое сообщение или прикрепите файл.")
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

private struct MessageBubble: View {
    let message: MessageInfo
    var isRead: Bool = false
    @Environment(\.rustgramAppearance) private var appearance
    @Environment(\.dynamicTypeSize) private var typeSize

    /// Адаптивный отступ пузыря от противоположного края: при больших
    /// размерах доступности отдаём ширину тексту, а не воздуху.
    private var opposingGutter: CGFloat {
        typeSize.isAccessibilitySize ? 12 : 40
    }

    private var bubbleShape: RoundedRectangle {
        RoundedRectangle(cornerRadius: appearance.cornerRadius)
    }

    private var mediaShape: RoundedRectangle {
        RoundedRectangle(cornerRadius: appearance.cornerRadius - 3)
    }

    @State private var showVideoPlayer = false
    @State private var audioPlayer: AVPlayer?
    @State private var isPlayingAudio = false

    var body: some View {
        HStack {
            if message.isOutgoing { Spacer(minLength: opposingGutter) }
            VStack(alignment: message.isOutgoing ? .trailing : .leading, spacing: 2) {
                if !message.isOutgoing && !message.senderName.isEmpty {
                    Text(message.senderName)
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                }

                if message.replyToMessageId > 0, let preview = message.replyPreview, !preview.isEmpty {
                    Text(preview)
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 4)
                        .background(appearance.palette.tone, in: mediaShape)
                }

                bubble

                if !message.reactions.isEmpty {
                    // Перенос реакций на новую строку: длинные цепочки
                    // больше не обрезаются на узких экранах и при крупном тексте.
                    ReactionFlowLayout(spacing: 4) {
                        ForEach(message.reactions, id: \.emoji) { reaction in
                            Text("\(reaction.emoji) \(reaction.count)")
                                .font(.caption2)
                                .padding(.horizontal, 6)
                                .padding(.vertical, 2)
                                .foregroundStyle(reaction.isChosen ? appearance.palette.onAccent : Color.primary)
                                .background(reaction.isChosen ? appearance.palette.accent : appearance.palette.surface, in: mediaShape)
                                .accessibilityLabel("Реакция \(reaction.emoji), количество: \(reaction.count)")
                                .accessibilityAddTraits(reaction.isChosen ? .isSelected : [])
                        }
                    }
                }

                HStack(spacing: 3) {
                    if message.isFailed {
                        Image(systemName: "exclamationmark.circle.fill")
                            .foregroundStyle(.red)
                            .accessibilityLabel("Не отправлено")
                    } else if message.isPending {
                        Image(systemName: "clock")
                            .accessibilityLabel("Отправляется")
                    } else if message.isOutgoing {
                        Image(systemName: isRead ? "checkmark.circle.fill" : "checkmark")
                            .foregroundStyle(isRead ? appearance.palette.accent : Color.secondary)
                            .accessibilityLabel(isRead ? "Прочитано" : "Отправлено")
                    }
                    if message.isEdited {
                        Text("изм.")
                    }
                    Text(Self.time(message.date))
                }
                .font(.system(.caption2, design: appearance.typeDesign))
                .foregroundStyle(.secondary)
            }
            if !message.isOutgoing { Spacer(minLength: opposingGutter) }
        }
        .onDisappear {
            audioPlayer?.pause()
            isPlayingAudio = false
        }
    }

    @ViewBuilder
    private var bubble: some View {
        switch message.kind {
        case .photo:
            photoBubble
        case .video:
            videoBubble
        case .document:
            documentBubble
        case .audio, .voice:
            audioBubble
        case .sticker:
            stickerBubble
        default:
            textBubble
        }
    }

    private var textBubble: some View {
        Text(message.text)
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .background(bubbleColor, in: bubbleShape)
            .foregroundStyle(.primary)
            .textSelection(.enabled)
            .contextMenu {
                Button {
                    UIPasteboard.general.string = message.text
                } label: {
                    Label("Копировать", systemImage: "doc.on.doc")
                }
            }
    }

    private var photoBubble: some View {
        VStack(alignment: .leading, spacing: 4) {
            if let path = message.mediaPath,
               let image = UIImage(contentsOfFile: path) {
                Image(uiImage: image)
                    .resizable()
                    .scaledToFit()
                    .frame(maxWidth: 260, maxHeight: 320)
                    .clipShape(mediaShape)
            } else {
                mediaPlaceholder(icon: "photo", title: "Загрузка фото…")
            }

            if let caption = mediaCaption {
                Text(caption)
                    .padding(.horizontal, 6)
                    .padding(.bottom, 2)
                    .textSelection(.enabled)
            }
        }
        .padding(4)
        .background(bubbleColor, in: bubbleShape)
    }

    private var videoBubble: some View {
        Button {
            if message.mediaPath != nil {
                showVideoPlayer = true
            }
        } label: {
            ZStack {
                if let path = message.mediaPath,
                   let image = videoThumbnail(path: path) {
                    Image(uiImage: image)
                        .resizable()
                        .scaledToFill()
                        .frame(width: 240, height: 160)
                        .clipped()
                } else {
                    mediaPlaceholder(icon: "video", title: "Видео")
                }

                Image(systemName: "play.circle.fill")
                    .font(.system(size: 46))
                    .foregroundStyle(.white)
                    .shadow(radius: 4)
            }
            .frame(width: 240, height: 160)
            .clipShape(mediaShape)
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Воспроизвести видео")
        .overlay(alignment: .bottomLeading) {
            if message.duration > 0 {
                Text(Self.duration(message.duration))
                    .font(.caption2)
                    .padding(.horizontal, 6)
                    .padding(.vertical, 2)
                    .background(.black.opacity(0.55), in: Capsule())
                    .foregroundStyle(.white)
                    .padding(8)
            }
        }
        .sheet(isPresented: $showVideoPlayer) {
            if let path = message.mediaPath {
                VideoPlayer(player: AVPlayer(url: URL(fileURLWithPath: path)))
                    .ignoresSafeArea()
            }
        }
    }

    private var documentBubble: some View {
        HStack(spacing: 10) {
            Image(systemName: "doc.fill")
                .font(.title2)
                .foregroundStyle(appearance.palette.accent)

            VStack(alignment: .leading, spacing: 2) {
                Text(message.fileName ?? mediaCaption ?? "Документ")
                    .font(.subheadline)
                    .lineLimit(1)
                if let caption = mediaCaption {
                    Text(caption)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(2)
                }
            }

            if let path = message.mediaPath {
                ShareLink(item: URL(fileURLWithPath: path)) {
                    Image(systemName: "square.and.arrow.up")
                        .font(.title3)
                        .frame(width: 44, height: 44)
                }
                .accessibilityLabel("Поделиться файлом")
            }
        }
        .padding(10)
        .background(bubbleColor, in: bubbleShape)
    }

    private var audioBubble: some View {
        HStack(spacing: 10) {
            Button(action: toggleAudio) {
                Image(systemName: isPlayingAudio ? "pause.circle.fill" : "play.circle.fill")
                    .font(.system(size: 34))
                    .foregroundStyle(appearance.palette.accent)
                    .frame(width: 44, height: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(message.mediaPath == nil)
            .accessibilityLabel(isPlayingAudio ? "Пауза" : "Воспроизвести аудио")

            VStack(alignment: .leading, spacing: 2) {
                Text(message.kind == .voice
                     ? "Голосовое сообщение"
                     : (message.fileName ?? "Аудио"))
                    .font(.subheadline)
                    .lineLimit(1)
                if message.duration > 0 {
                    Text(Self.duration(message.duration))
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
        }
        .padding(10)
        .background(bubbleColor, in: bubbleShape)
    }

    private var stickerBubble: some View {
        Group {
            if let path = message.mediaPath,
               let image = UIImage(contentsOfFile: path) {
                Image(uiImage: image)
                    .resizable()
                    .scaledToFit()
                    .frame(maxWidth: 140, maxHeight: 140)
            } else {
                Text(message.text)
                    .font(.system(size: 54))
            }
        }
    }

    private func mediaPlaceholder(icon: String, title: String) -> some View {
        HStack(spacing: 8) {
            Image(systemName: icon)
                .font(.title2)
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(.subheadline)
                if message.duration > 0 {
                    Text(Self.duration(message.duration))
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
        }
        .frame(width: 240, height: 120)
        .background(appearance.palette.surface, in: mediaShape)
    }

    private var bubbleColor: Color {
        message.isOutgoing ? appearance.palette.tone : appearance.palette.surface
    }

    /// Текст без служебных подписей вроде «📷 Фото: ».
    private var mediaCaption: String? {
        var text = message.text
        let prefixes = [
            "📷 Фото: ",
            "🎬 Видео: ",
            "📄 Документ: ",
            "🎵 Музыка: ",
            "🎤 Голосовое сообщение: ",
            "🎞 Gif: ",
        ]
        for prefix in prefixes where text.hasPrefix(prefix) {
            text.removeFirst(prefix.count)
            break
        }

        let placeholders = [
            "📷 Фото", "🎬 Видео", "📄 Документ", "🎵 Музыка",
            "🎤 Голосовое сообщение", "🎞 Gif", "Стикер", "Сообщение",
        ]
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty || placeholders.contains(trimmed) {
            return nil
        }
        return trimmed
    }

    private func toggleAudio() {
        guard let path = message.mediaPath else { return }
        if audioPlayer == nil {
            audioPlayer = AVPlayer(url: URL(fileURLWithPath: path))
        }
        if isPlayingAudio {
            audioPlayer?.pause()
        } else {
            audioPlayer?.play()
        }
        isPlayingAudio.toggle()
    }

    private func videoThumbnail(path: String) -> UIImage? {
        let asset = AVAsset(url: URL(fileURLWithPath: path))
        let generator = AVAssetImageGenerator(asset: asset)
        generator.appliesPreferredTrackTransform = true
        let time = CMTime(seconds: 0.1, preferredTimescale: 600)
        guard let cgImage = try? generator.copyCGImage(at: time, actualTime: nil) else {
            return nil
        }
        return UIImage(cgImage: cgImage)
    }

    private static func time(_ timestamp: Int64) -> String {
        let date = Date(timeIntervalSince1970: TimeInterval(timestamp))
        return date.formatted(date: .omitted, time: .shortened)
    }

    private static func duration(_ seconds: Int64) -> String {
        let total = max(0, seconds)
        return String(format: "%d:%02d", total / 60, total % 60)
    }
}

/// Перенос строк для цепочек реакций: элементы укладываются в строки
/// по доступной ширине и переходят на новую, когда место кончилось.
/// Работает на iOS 16 через протокол Layout.
private struct ReactionFlowLayout: Layout {
    var spacing: CGFloat = 4

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        flow(proposal: proposal, subviews: subviews).size
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let result = flow(proposal: proposal, subviews: subviews)
        for (index, subview) in subviews.enumerated() {
            let size = subview.sizeThatFits(.unspecified)
            subview.place(
                at: CGPoint(x: bounds.minX + result.positions[index].x,
                            y: bounds.minY + result.positions[index].y),
                anchor: .topLeading,
                proposal: ProposedViewSize(size)
            )
        }
    }

    private func flow(proposal: ProposedViewSize, subviews: Subviews)
        -> (size: CGSize, positions: [CGPoint]) {
        let maxWidth = proposal.width ?? .infinity
        var positions: [CGPoint] = []
        var x: CGFloat = 0
        var y: CGFloat = 0
        var rowHeight: CGFloat = 0
        var usedWidth: CGFloat = 0
        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            if x > 0, x + size.width > maxWidth {
                x = 0
                y += rowHeight + spacing
                rowHeight = 0
            }
            positions.append(CGPoint(x: x, y: y))
            x += size.width + spacing
            rowHeight = max(rowHeight, size.height)
            usedWidth = max(usedWidth, x - spacing)
        }
        let width = maxWidth.isFinite ? min(usedWidth, maxWidth) : usedWidth
        return (CGSize(width: width, height: y + rowHeight), positions)
    }
}
