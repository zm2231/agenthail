import AVFAudio
import Foundation
import UIKit

enum CallFailure: Error {
    case connection, answer, dropped, busy, inactive, ended
    case refused(Int)

    var text: String {
        switch self {
        case .connection: "This phone couldn't set up the call's audio. Call again."
        case .answer: "This phone couldn't use the audio the computer offered. Call again."
        case .dropped: "The call's connection closed. Call again to resume this conversation."
        case .busy: "This phone is still ending the last call. Try again in a moment."
        case .inactive: "iOS didn't turn on call audio. Call again once any other call has ended."
        case .ended: "The call ended."
        case .refused(let code): "iOS refused to start the call (\(code))."
        }
    }
}

@MainActor
protocol CallPeer: AnyObject {
    var onEvent: ((String, String) -> Void)? { get set }
    func offer() async throws -> String
    func answer(_ sdp: String) async throws
    func mute(_ muted: Bool)
    func end()
}

@MainActor
final class PhoneCall {
    var onEvent: (@MainActor (String, String, String) -> Void)?
    private let system: any CallSystem
    private let makePeer: @MainActor () -> any CallPeer
    private let audioSession: @MainActor (AVAudioSession, Bool) -> Void
    private var peer: (any CallPeer)?
    private var attempt: String?
    private var muted = false
    private var held = false

    init(system: any CallSystem, makePeer: @escaping @MainActor () -> any CallPeer, audioSession: @escaping @MainActor (AVAudioSession, Bool) -> Void) {
        self.system = system
        self.makePeer = makePeer
        self.audioSession = audioSession
    }

    func start(_ attempt: String, name: String) {
        end()
        guard let id = UUID(uuidString: attempt) else { return say(attempt, "error", CallFailure.connection.text) }
        self.attempt = attempt
        muted = false
        held = false
        let peer = makePeer()
        self.peer = peer
        listen(attempt, to: peer)
        Task {
            do {
                guard self.attempt == attempt else { return }
                try await system.start(id: id, name: name)
                guard self.attempt == attempt else { return }
                let sdp = try await peer.offer()
                guard self.attempt == attempt else { return }
                say(attempt, "offer", sdp)
            } catch {
                fail(attempt, error, .inactive)
            }
        }
    }

    private func listen(_ attempt: String, to peer: any CallPeer) {
        peer.onEvent = { [weak self] kind, value in
            guard let self, self.attempt == attempt else { return }
            if kind == "connection", value == "connected" { self.system.connected() }
            self.say(attempt, kind, value)
        }
        system.onEnd = { [weak self] cause in
            guard let self, self.attempt == attempt else { return }
            self.end()
            self.say(attempt, "ended", cause)
        }
        system.onMute = { [weak self] muted in
            guard let self, self.attempt == attempt else { return }
            self.muted = muted
            self.silence()
            self.say(attempt, "mute", String(muted))
        }
        system.onHold = { [weak self] held in
            guard let self, self.attempt == attempt else { return }
            self.held = held
            self.silence()
            self.say(attempt, "held", String(held))
        }
        system.onActivation = { [weak self] session, active in
            guard let self else { return }
            if !active { self.audioSession(session, false) }
            guard self.attempt == attempt else { return }
            if active { self.audioSession(session, true) }
            self.say(attempt, "audio", active ? "on" : "off")
        }
    }

    func answer(_ attempt: String, sdp: String) {
        guard self.attempt == attempt, let peer else { return }
        Task {
            do { try await peer.answer(sdp) } catch { fail(attempt, error, .answer) }
        }
    }

    func mute(_ attempt: String, _ muted: Bool) {
        guard self.attempt == attempt else { return }
        self.muted = muted
        silence()
        system.mute(muted)
    }

    func end() {
        attempt = nil
        peer?.end()
        peer = nil
        system.end()
    }

    private func silence() { peer?.mute(muted || held) }

    private func fail(_ attempt: String, _ error: any Error, _ otherwise: CallFailure) {
        guard self.attempt == attempt else { return }
        end()
        say(attempt, "error", (error as? CallFailure ?? otherwise).text)
    }

    private func say(_ attempt: String, _ kind: String, _ value: String) { onEvent?(attempt, kind, value) }
}

@MainActor
final class Finishing {
    private var task = UIBackgroundTaskIdentifier.invalid

    func set(_ on: Bool) {
        if on, task == .invalid {
            task = UIApplication.shared.beginBackgroundTask(withName: "End the call") { [weak self] in self?.set(false) }
        } else if !on, task != .invalid {
            UIApplication.shared.endBackgroundTask(task)
            task = .invalid
        }
    }
}
