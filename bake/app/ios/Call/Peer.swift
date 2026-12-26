import AVFAudio
import Foundation
@preconcurrency import WebRTC

@MainActor
final class WebRTCPeer: CallPeer {
    var onEvent: ((String, String) -> Void)?
    private static let factory = RTCPeerConnectionFactory()
    private var connection: RTCPeerConnection?
    private var channel: RTCDataChannel?
    private var microphone: RTCAudioTrack?
    private var delegate: ConnectionDelegate?
    private var channelDelegate: ChannelDelegate?
    private var muted = false

    init() {
        let audio = RTCAudioSession.sharedInstance()
        audio.useManualAudio = true
        audio.isAudioEnabled = false
        let configuration = RTCAudioSessionConfiguration.webRTC()
        configuration.category = AVAudioSession.Category.playAndRecord.rawValue
        configuration.mode = AVAudioSession.Mode.voiceChat.rawValue
        configuration.categoryOptions = callAudioOptions
        RTCAudioSessionConfiguration.setWebRTC(configuration)
    }

    static func audioSession(_ session: AVAudioSession, active: Bool) {
        let audio = RTCAudioSession.sharedInstance()
        if active { audio.audioSessionDidActivate(session) } else { audio.audioSessionDidDeactivate(session) }
        audio.isAudioEnabled = active
    }

    func offer() async throws -> String {
        let configuration = RTCConfiguration()
        configuration.sdpSemantics = .unifiedPlan
        configuration.continualGatheringPolicy = .gatherContinually
        let events: @Sendable (String, String) -> Void = { [weak self] kind, value in
            Task { @MainActor in self?.onEvent?(kind, value) }
        }
        let delegate = ConnectionDelegate(events: events)
        self.delegate = delegate
        let none = RTCMediaConstraints(mandatoryConstraints: nil, optionalConstraints: nil)
        guard let connection = Self.factory.peerConnection(with: configuration, constraints: none, delegate: delegate) else {
            throw CallFailure.connection
        }
        self.connection = connection
        let track = Self.factory.audioTrack(with: Self.factory.audioSource(with: none), trackId: "agenthail-microphone")
        track.isEnabled = !muted
        microphone = track
        connection.add(track, streamIds: ["agenthail-audio"])
        guard let channel = connection.dataChannel(forLabel: "oai-events", configuration: RTCDataChannelConfiguration()) else {
            throw CallFailure.connection
        }
        self.channel = channel
        channelDelegate = ChannelDelegate(events: events)
        channel.delegate = channelDelegate
        let wanted = RTCMediaConstraints(mandatoryConstraints: ["OfferToReceiveAudio": "true", "OfferToReceiveVideo": "false"], optionalConstraints: nil)
        let offer: RTCSessionDescription = try await withCheckedThrowingContinuation { continuation in
            connection.offer(for: wanted) { sdp, _ in
                if let sdp { continuation.resume(returning: sdp) } else { continuation.resume(throwing: CallFailure.connection) }
            }
        }
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, any Error>) in
            connection.setLocalDescription(offer) { error in
                if error == nil { continuation.resume() } else { continuation.resume(throwing: CallFailure.connection) }
            }
        }
        return connection.localDescription?.sdp ?? offer.sdp
    }

    func answer(_ sdp: String) async throws {
        guard let connection else { throw CallFailure.answer }
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, any Error>) in
            connection.setRemoteDescription(RTCSessionDescription(type: .answer, sdp: sdp)) { error in
                if error == nil { continuation.resume() } else { continuation.resume(throwing: CallFailure.answer) }
            }
        }
    }

    func mute(_ muted: Bool) {
        self.muted = muted
        microphone?.isEnabled = !muted
    }

    func end() {
        onEvent = nil
        microphone?.isEnabled = false
        channel?.delegate = nil
        channel?.close()
        connection?.close()
        RTCAudioSession.sharedInstance().isAudioEnabled = false
        microphone = nil
        channel = nil
        connection = nil
        delegate = nil
        channelDelegate = nil
    }
}

private final class ConnectionDelegate: NSObject, RTCPeerConnectionDelegate, Sendable {
    private let events: @Sendable (String, String) -> Void
    init(events: @escaping @Sendable (String, String) -> Void) { self.events = events }
    func peerConnection(_: RTCPeerConnection, didChange _: RTCSignalingState) {}
    func peerConnection(_: RTCPeerConnection, didAdd _: RTCMediaStream) {}
    func peerConnection(_: RTCPeerConnection, didRemove _: RTCMediaStream) {}
    func peerConnectionShouldNegotiate(_: RTCPeerConnection) {}
    func peerConnection(_: RTCPeerConnection, didChange _: RTCIceConnectionState) {}
    func peerConnection(_: RTCPeerConnection, didChange _: RTCIceGatheringState) {}
    func peerConnection(_: RTCPeerConnection, didGenerate _: RTCIceCandidate) {}
    func peerConnection(_: RTCPeerConnection, didRemove _: [RTCIceCandidate]) {}
    func peerConnection(_: RTCPeerConnection, didOpen _: RTCDataChannel) {}
    func peerConnection(_: RTCPeerConnection, didChange state: RTCPeerConnectionState) {
        let value = switch state {
        case .new: "new"
        case .connecting: "connecting"
        case .connected: "connected"
        case .disconnected: "disconnected"
        case .closed: "closed"
        case .failed: "failed"
        @unknown default: "failed"
        }
        events("connection", value)
    }
}

private final class ChannelDelegate: NSObject, RTCDataChannelDelegate, Sendable {
    private let events: @Sendable (String, String) -> Void
    init(events: @escaping @Sendable (String, String) -> Void) { self.events = events }
    func dataChannelDidChangeState(_ channel: RTCDataChannel) {
        if channel.readyState == .open { events("channel", "open") }
        if channel.readyState == .closed { events("error", CallFailure.dropped.text) }
    }
    func dataChannel(_: RTCDataChannel, didReceiveMessageWith _: RTCDataBuffer) {}
}
