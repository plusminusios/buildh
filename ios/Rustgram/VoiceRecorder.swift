import AVFoundation
import Foundation

@MainActor
final class VoiceRecorder: NSObject, ObservableObject, AVAudioRecorderDelegate {
    @Published private(set) var isRecording = false
    @Published private(set) var duration: TimeInterval = 0

    private var recorder: AVAudioRecorder?
    private var timer: Timer?
    private var recordingURL: URL?

    func start() async throws {
        guard !isRecording else { return }

        let session = AVAudioSession.sharedInstance()
        let allowed: Bool
        if #available(iOS 17.0, *) {
            allowed = await AVAudioApplication.requestRecordPermission()
        } else {
            allowed = await withCheckedContinuation { continuation in
                session.requestRecordPermission { continuation.resume(returning: $0) }
            }
        }
        guard allowed else { throw VoiceRecorderError.permissionDenied }

        try session.setCategory(.playAndRecord, mode: .spokenAudio, options: [.defaultToSpeaker, .allowBluetoothHFP])
        try session.setActive(true, options: .notifyOthersOnDeactivation)

        let url = FileManager.default.temporaryDirectory
            .appendingPathComponent("voice-\(UUID().uuidString).caf")
        let settings: [String: Any] = [
            AVFormatIDKey: kAudioFormatOpus,
            AVSampleRateKey: 48_000,
            AVNumberOfChannelsKey: 1,
            AVEncoderBitRateKey: 32_000,
            AVEncoderAudioQualityKey: AVAudioQuality.high.rawValue,
        ]
        let recorder = try AVAudioRecorder(url: url, settings: settings)
        recorder.delegate = self
        recorder.isMeteringEnabled = true
        guard recorder.prepareToRecord(), recorder.record() else {
            throw VoiceRecorderError.couldNotStart
        }

        self.recorder = recorder
        recordingURL = url
        duration = 0
        isRecording = true
        timer?.invalidate()
        timer = Timer.scheduledTimer(withTimeInterval: 0.2, repeats: true) { [weak self] _ in
            Task { @MainActor in
                self?.duration = self?.recorder?.currentTime ?? 0
            }
        }
    }

    func finish() -> (url: URL, duration: Int64)? {
        guard isRecording, let url = recordingURL else { return nil }
        let seconds = max(1, Int64(ceil(recorder?.currentTime ?? duration)))
        stopSession()
        return (url, seconds)
    }

    func cancel() {
        let url = recordingURL
        stopSession()
        if let url { try? FileManager.default.removeItem(at: url) }
    }

    private func stopSession() {
        recorder?.stop()
        recorder = nil
        timer?.invalidate()
        timer = nil
        isRecording = false
        duration = 0
        recordingURL = nil
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }
}

enum VoiceRecorderError: LocalizedError {
    case permissionDenied
    case couldNotStart

    var errorDescription: String? {
        switch self {
        case .permissionDenied:
            return "Доступ к микрофону запрещён. Разрешите его в настройках iOS."
        case .couldNotStart:
            return "Не удалось начать запись голосового сообщения."
        }
    }
}
