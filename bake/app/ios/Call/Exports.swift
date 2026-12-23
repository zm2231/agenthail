import AVFAudio
import Foundation

public typealias CallListener = @convention(c) (UnsafePointer<CChar>, UnsafePointer<CChar>, UnsafePointer<CChar>) -> Void

@MainActor private let finishing = Finishing()
@MainActor private var listener: CallListener?
@MainActor private let call: PhoneCall = {
#if targetEnvironment(simulator)
    let system = SimulatorCall()
#else
    let system = CallKitCall()
#endif
    let call = PhoneCall(system: system, makePeer: { WebRTCPeer() }, audioSession: WebRTCPeer.audioSession)
    call.onEvent = { tell($0, $1, $2) }
    return call
}()

@MainActor private func tell(_ attempt: String, _ kind: String, _ value: String) { listener?(attempt, kind, value) }

@_cdecl("agenthail_call_listen")
public func callListen(_ told: @escaping CallListener) {
    nonisolated(unsafe) let told = told
    MainActor.assumeIsolated { listener = told }
}

@_cdecl("agenthail_call_ask")
public func callAsk(_ attempt: UnsafePointer<CChar>) {
    let attempt = String(cString: attempt)
    AVAudioApplication.requestRecordPermission { granted in
        Task { @MainActor in tell(attempt, "microphone", granted ? "granted" : "denied") }
    }
}

@_cdecl("agenthail_call_start")
public func callStart(_ attempt: UnsafePointer<CChar>, _ name: UnsafePointer<CChar>) {
    let (attempt, name) = (String(cString: attempt), String(cString: name))
    MainActor.assumeIsolated { call.start(attempt, name: name) }
}

@_cdecl("agenthail_call_answer")
public func callAnswer(_ attempt: UnsafePointer<CChar>, _ sdp: UnsafePointer<CChar>) {
    let (attempt, sdp) = (String(cString: attempt), String(cString: sdp))
    MainActor.assumeIsolated { call.answer(attempt, sdp: sdp) }
}

@_cdecl("agenthail_call_mute")
public func callMute(_ attempt: UnsafePointer<CChar>, _ muted: Bool) {
    let attempt = String(cString: attempt)
    MainActor.assumeIsolated { call.mute(attempt, muted) }
}

@_cdecl("agenthail_call_end")
public func callEnd() {
    MainActor.assumeIsolated { call.end() }
}

@_cdecl("agenthail_call_finishing")
public func callFinishing(_ on: Bool) {
    MainActor.assumeIsolated { finishing.set(on) }
}
