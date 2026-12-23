import AVFAudio
import CallKit
import Foundation

@MainActor
protocol CallSystem: AnyObject {
    var onEnd: ((String) -> Void)? { get set }
    var onMute: ((Bool) -> Void)? { get set }
    var onHold: ((Bool) -> Void)? { get set }
    var onActivation: ((AVAudioSession, Bool) -> Void)? { get set }
    func start(id: UUID, name: String) async throws
    func connected()
    func end()
    func mute(_ muted: Bool)
}

let callAudioOptions: AVAudioSession.CategoryOptions = [.allowBluetoothHFP, .defaultToSpeaker]

@MainActor
func prepareCallAudio(_ session: AVAudioSession) throws {
    try session.setCategory(.playAndRecord, mode: .voiceChat, options: callAudioOptions)
}

@MainActor
final class CallKitCall: NSObject, CallSystem, @preconcurrency CXProviderDelegate {
    var onEnd: ((String) -> Void)?
    var onMute: ((Bool) -> Void)?
    var onHold: ((Bool) -> Void)?
    var onActivation: ((AVAudioSession, Bool) -> Void)?
    private let controller = CXCallController()
    private lazy var provider: CXProvider = {
        let configuration = CXProviderConfiguration()
        configuration.supportsVideo = false
        configuration.maximumCallGroups = 1
        configuration.maximumCallsPerCallGroup = 1
        configuration.supportedHandleTypes = [.generic]
        configuration.includesCallsInRecents = false
        let provider = CXProvider(configuration: configuration)
        provider.setDelegate(self, queue: .main)
        return provider
    }()
    private var callID: UUID?
    private var name = ""
    private var begun = false
    private var activation: CheckedContinuation<Void, any Error>?
    private var deadline: Task<Void, Never>?

    func start(id: UUID, name: String) async throws {
        guard callID == nil else { throw CallFailure.busy }
        _ = provider
        callID = id
        begun = false
        self.name = name
        try await withCheckedThrowingContinuation { continuation in
            activation = continuation
            let action = CXStartCallAction(call: id, handle: CXHandle(type: .generic, value: name))
            controller.request(CXTransaction(action: action)) { [weak self] error in
                guard let code = (error as NSError?)?.code else { return }
                Task { @MainActor in self?.fail(id, .refused(code)) }
            }
            deadline = Task { [weak self] in
                do { try await Task.sleep(for: .seconds(20)) } catch { return }
                guard let self, self.activation != nil else { return }
                self.fail(id, .inactive)
            }
        }
    }

    func connected() {
        guard let callID else { return }
        provider.reportOutgoingCall(with: callID, connectedAt: Date())
    }

    func end() {
        guard let id = callID else { return }
        callID = nil
        settle(CallFailure.ended)
        provider.reportCall(with: id, endedAt: Date(), reason: .remoteEnded)
    }

    func mute(_ muted: Bool) {
        guard let callID else { return }
        controller.request(CXTransaction(action: CXSetMutedCallAction(call: callID, muted: muted))) { _ in }
    }

    private func fail(_ id: UUID, _ failure: CallFailure) {
        guard callID == id else { return }
        settle(failure)
        end()
    }

    private func settle(_ failure: CallFailure? = nil) {
        deadline?.cancel()
        deadline = nil
        let waiting = activation
        activation = nil
        if let failure { waiting?.resume(throwing: failure) } else { waiting?.resume() }
    }

    func providerDidReset(_: CXProvider) {
        guard callID != nil else { return }
        callID = nil
        settle(.ended)
        onEnd?("system_reset")
    }

    func provider(_ provider: CXProvider, perform action: CXStartCallAction) {
        guard action.callUUID == callID else { return action.fail() }
        do {
            try prepareCallAudio(.sharedInstance())
        } catch {
            action.fail()
            return fail(action.callUUID, .inactive)
        }
        let update = CXCallUpdate()
        update.localizedCallerName = name
        update.supportsHolding = true
        update.supportsGrouping = false
        update.supportsUngrouping = false
        update.supportsDTMF = false
        update.hasVideo = false
        provider.reportCall(with: action.callUUID, updated: update)
        provider.reportOutgoingCall(with: action.callUUID, startedConnectingAt: Date())
        begun = true
        action.fulfill()
    }

    func provider(_: CXProvider, perform action: CXEndCallAction) {
        action.fulfill()
        guard action.callUUID == callID else { return }
        callID = nil
        settle(.ended)
        onEnd?("user_hangup")
    }

    func provider(_: CXProvider, perform action: CXSetMutedCallAction) {
        guard action.callUUID == callID else { return action.fail() }
        onMute?(action.isMuted)
        action.fulfill()
    }

    func provider(_: CXProvider, perform action: CXSetHeldCallAction) {
        guard action.callUUID == callID else { return action.fail() }
        onHold?(action.isOnHold)
        action.fulfill()
    }

    func provider(_: CXProvider, didActivate session: AVAudioSession) {
        guard callID != nil, begun else { return }
        onActivation?(session, true)
        settle()
    }

    func provider(_: CXProvider, didDeactivate session: AVAudioSession) {
        onActivation?(session, false)
    }
}

#if targetEnvironment(simulator)
@MainActor
final class SimulatorCall: CallSystem {
    var onEnd: ((String) -> Void)?
    var onMute: ((Bool) -> Void)?
    var onHold: ((Bool) -> Void)?
    var onActivation: ((AVAudioSession, Bool) -> Void)?
    private var active = false

    func start(id _: UUID, name _: String) async throws {
        guard !active else { throw CallFailure.busy }
        let session = AVAudioSession.sharedInstance()
        try prepareCallAudio(session)
        try session.setActive(true)
        active = true
        onActivation?(session, true)
    }

    func connected() {}

    func end() {
        guard active else { return }
        active = false
        let session = AVAudioSession.sharedInstance()
        try? session.setActive(false, options: .notifyOthersOnDeactivation)
        onActivation?(session, false)
    }

    func mute(_ muted: Bool) { if active { onMute?(muted) } }
}
#endif
