import AVFAudio
import Foundation

@MainActor
final class FakeSystem: CallSystem {
    var onEnd: ((String) -> Void)?
    var onMute: ((Bool) -> Void)?
    var onHold: ((Bool) -> Void)?
    var onActivation: ((AVAudioSession, Bool) -> Void)?
    var refusal: CallFailure?
    var waits = false
    var running = false
    var connections = 0
    var starts = 0
    private var waiting: CheckedContinuation<Void, any Error>?

    func start(id _: UUID, name _: String) async throws {
        starts += 1
        if let refusal { throw refusal }
        running = true
        if waits { try await withCheckedThrowingContinuation { waiting = $0 } }
        onActivation?(.sharedInstance(), true)
    }

    func proceed() {
        waiting?.resume()
        waiting = nil
    }

    func connected() { connections += 1 }

    func end() {
        guard running else { return }
        running = false
        waiting?.resume(throwing: CallFailure.ended)
        waiting = nil
        onActivation?(.sharedInstance(), false)
    }

    func mute(_ muted: Bool) { onMute?(muted) }
}

@MainActor
final class FakePeer: CallPeer {
    var onEvent: ((String, String) -> Void)?
    var fails = false
    var offers = 0
    var answers: [String] = []
    var muted = false
    var ended = false

    func offer() async throws -> String {
        offers += 1
        if fails { throw NSError(domain: "library", code: 7, userInfo: [NSLocalizedDescriptionKey: "secret library text"]) }
        return "v=0 offer"
    }

    func answer(_ sdp: String) async throws {
        if fails { throw CallFailure.answer }
        answers.append(sdp)
    }

    func mute(_ muted: Bool) { self.muted = muted }
    func end() { ended = true }
}

@MainActor
final class Rig {
    let system = FakeSystem()
    var peers: [FakePeer] = []
    var said: [String] = []
    var audio = false
    var peerFails = false
    private(set) var call: PhoneCall!
    var peer: FakePeer { peers[peers.count - 1] }

    init() {
        call = PhoneCall(system: system, makePeer: { [unowned self] in
            let peer = FakePeer()
            peer.fails = peerFails
            peers.append(peer)
            return peer
        }, audioSession: { [unowned self] _, active in audio = active })
        call.onEvent = { [unowned self] attempt, kind, value in said.append("\(attempt.prefix(1)) \(kind) \(value)") }
    }

    func settle() async { try? await Task.sleep(for: .milliseconds(30)) }

    func start(_ attempt: String) async {
        call.start(attempt, name: "Orchestrator")
        await settle()
    }

    var off: Bool { !audio && !system.running && peers.allSatisfy(\.ended) }
}

let first = "A0000000-0000-4000-8000-000000000001"
let second = "B0000000-0000-4000-8000-000000000002"

@main
@MainActor
struct CallTests {
    static var failures = 0

    static func expect(_ held: Bool, _ what: String, line: Int = #line) {
        if held { return }
        failures += 1
        print("FAILED line \(line): \(what)")
    }

    static func main() async {
        let tests: [(String, @MainActor () async -> Void)] = [
            ("an offer waits for the call's audio", offerWaits),
            ("every ending releases the audio", endings),
            ("a refused start says why and leaves nothing on", refused),
            ("a library error never shows its own words", libraryError),
            ("ending while iOS decides starts nothing", endedEarly),
            ("a call ended before it began never reaches iOS", endedAtOnce),
            ("an earlier call can't touch the next", stale),
            ("an earlier call's audio going off late leaves the next one its own", lateDeactivation),
            ("hold and mute silence the microphone together", silence),
        ]
        for (name, test) in tests {
            let before = failures
            await test()
            print(failures == before ? "ok      \(name)" : "FAILED  \(name)")
        }
        print("\(tests.count) call tests, \(failures) failures")
        exit(failures == 0 ? 0 : 1)
    }

    static func offerWaits() async {
        let rig = Rig()
        rig.system.waits = true
        await rig.start(first)
        expect(rig.peer.offers == 0 && rig.said.isEmpty, "no offer before iOS turns the audio on")
        rig.call.end()
        let ready = Rig()
        await ready.start(first)
        expect(ready.said == ["A audio on", "A offer v=0 offer"], "\(ready.said)")
        ready.call.answer(first, sdp: "v=0 answer")
        await ready.settle()
        expect(ready.peer.answers == ["v=0 answer"], "the answer reaches the audio")
        ready.peer.onEvent?("connection", "connected")
        expect(ready.system.connections == 1, "iOS hears that the call connected")
    }

    static func endings() async {
        let endings: [(String, String?, @MainActor (Rig) -> Void)] = [
            ("the app hangs up", nil, { $0.call.end() }),
            ("the lock screen hangs up", "A ended user_hangup", { $0.system.running = false; $0.audio = false; $0.system.onEnd?("user_hangup") }),
            ("iOS resets its calls", "A ended system_reset", { $0.system.running = false; $0.audio = false; $0.system.onEnd?("system_reset") }),
        ]
        for (name, says, end) in endings {
            let rig = Rig()
            await rig.start(first)
            expect(rig.audio && rig.system.running, "\(name): the call is up first")
            rig.said = []
            end(rig)
            await rig.settle()
            expect(rig.off, "\(name): something stayed on")
            expect(rig.said == (says.map { [$0] } ?? []), "\(name): \(rig.said)")
            await rig.start(second)
            expect(rig.said.last == "B offer v=0 offer", "\(name): the next call starts")
        }
    }

    static func refused() async {
        let rig = Rig()
        rig.system.refusal = .refused(2)
        await rig.start(first)
        expect(rig.said == ["A error iOS refused to start the call (2)."], "\(rig.said)")
        expect(rig.off && rig.peer.offers == 0, "nothing stays on")
        rig.system.refusal = nil
        await rig.start(second)
        expect(rig.said.last == "B offer v=0 offer", "the next try works")
        let bad = Rig()
        await bad.start("not an id")
        expect(bad.peers.isEmpty && bad.said.count == 1, "\(bad.said)")
    }

    static func libraryError() async {
        let rig = Rig()
        rig.peerFails = true
        await rig.start(first)
        expect(rig.said.contains { $0.hasPrefix("A error ") } && !rig.said.contains { $0.contains("secret") }, "\(rig.said)")
        expect(rig.off, "nothing stays on")
        rig.peerFails = false
        await rig.start(second)
        rig.peer.fails = true
        rig.call.answer(second, sdp: "v=0 answer")
        await rig.settle()
        expect(rig.said.last == "B error \(CallFailure.answer.text)", "\(rig.said)")
        expect(rig.off, "nothing stays on after a refused answer")
    }

    static func endedEarly() async {
        let rig = Rig()
        rig.system.waits = true
        await rig.start(first)
        rig.call.end()
        await rig.settle()
        expect(rig.said.isEmpty && rig.off && rig.peer.offers == 0, "\(rig.said)")
    }

    static func endedAtOnce() async {
        let rig = Rig()
        rig.call.start(first, name: "Orchestrator")
        rig.call.end()
        await rig.settle()
        expect(rig.system.starts == 0 && rig.off && rig.peer.offers == 0 && rig.said.isEmpty, "\(rig.said)")
        rig.call.start(first, name: "Orchestrator")
        rig.call.start(second, name: "Orchestrator")
        await rig.settle()
        expect(rig.system.starts == 1 && rig.said == ["B audio on", "B offer v=0 offer"], "\(rig.said)")
    }

    static func lateDeactivation() async {
        let rig = Rig()
        await rig.start(first)
        rig.system.waits = true
        await rig.start(second)
        rig.system.onActivation?(.sharedInstance(), false)
        expect(!rig.audio, "nothing is on until iOS turns the next call's audio on")
        rig.system.proceed()
        await rig.settle()
        expect(rig.audio && rig.system.running && rig.said.last == "B offer v=0 offer", "\(rig.said)")
    }

    static func stale() async {
        let rig = Rig()
        await rig.start(first)
        let earlier = rig.peer.onEvent
        await rig.start(second)
        expect(rig.peers[0].ended && !rig.peers[1].ended, "a new call ends the one before")
        rig.said = []
        earlier?("connection", "failed")
        rig.call.answer(first, sdp: "v=0 late")
        rig.call.mute(first, true)
        await rig.settle()
        expect(rig.said.isEmpty && rig.peer.answers.isEmpty && !rig.peer.muted, "\(rig.said)")
    }

    static func silence() async {
        let rig = Rig()
        await rig.start(first)
        rig.system.onHold?(true)
        expect(rig.peer.muted, "a held call sends nothing")
        rig.call.mute(first, true)
        rig.system.onHold?(false)
        expect(rig.peer.muted, "still muted after the hold")
        rig.system.onMute?(false)
        expect(!rig.peer.muted, "unmuting from the lock screen")
        expect(rig.said.suffix(4) == ["A held true", "A mute true", "A held false", "A mute false"], "\(rig.said)")
        rig.system.onActivation?(.sharedInstance(), false)
        expect(!rig.audio && rig.said.last == "A audio off", "iOS taking the audio away reaches the library")
        rig.system.onActivation?(.sharedInstance(), true)
        expect(rig.audio, "and giving it back")
    }
}
