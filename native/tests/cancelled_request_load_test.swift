@testable import AgenthailHelpers
import Foundation

final class HeldRequestsStub: URLProtocol, @unchecked Sendable {
    nonisolated(unsafe) static var arrived = 0
    nonisolated(unsafe) static var freed: Set<Int> = []
    nonisolated(unsafe) static var failing = false
    static let condition = NSCondition()

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    static var held: Int { condition.withLock { arrived } }
    static func free(_ ticket: Int) { condition.withLock { freed.insert(ticket); condition.broadcast() } }

    override func startLoading() {
        guard request.url?.path == "/api/v1/requests" else {
            client?.urlProtocol(self, didFailWithError: URLError(.unsupportedURL))
            return
        }
        let ticket = Self.condition.withLock { defer { Self.arrived += 1 }; return Self.arrived }
        Thread.detachNewThread { [self] in
            let failing = Self.condition.withLock {
                while !Self.freed.contains(ticket) { Self.condition.wait() }
                return Self.failing
            }
            if failing {
                client?.urlProtocol(self, didFailWithError: URLError(.cannotConnectToHost))
                return
            }
            let response = HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: nil, headerFields: ["Content-Type": "application/json"])!
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: Data(#"{"permissionMode":"load\#(ticket)","requests":[]}"#.utf8))
            client?.urlProtocolDidFinishLoading(self)
        }
    }

    override func stopLoading() {}
}

@main
struct CancelledRequestLoadTest {
    @MainActor
    static func main() async {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [HeldRequestsStub.self]
        let api = AgenthailAPI(baseURL: URL(string: "http://agenthail.test")!, token: "t", session: URLSession(configuration: configuration))
        let model = AgenthailModel(connecting: false, api: api)
        let pane = model.openPane()
        var capabilities = Capabilities()
        capabilities.respond = true
        let session = SessionState(id: "S", surface: "claude", name: "s", alias: nil, status: "busy", lastActive: nil, queueCount: 0, open: true, current: true, currentReason: nil, capabilities: capabilities, readOnly: nil, readOnlyReason: nil)
        var waiting = session
        waiting.waitingOn = WaitingState(kind: "permission", id: "p1")
        pane.select("S")

        let first = Task { await pane.syncRequests(for: session) }
        await arrivals(1)
        first.cancel()
        await pane.syncRequests(for: session)
        HeldRequestsStub.free(0)
        await first.value
        check(pane.requests?.permissionMode == "load0", "a load the view gave up on never landed, and its restart with the same key fetched nothing: \(String(describing: pane.requests?.permissionMode))")
        check(pane.requestError == nil && model.operationError == nil, "a load the view gave up on showed an error: \(pane.requestError ?? model.operationError ?? "")")

        let a = Task { await pane.syncRequests(for: waiting) }
        await arrivals(2)
        let b = Task { await pane.syncRequests(for: session) }
        await arrivals(3)
        a.cancel()
        let c = Task { await pane.syncRequests(for: waiting) }
        await arrivals(4)
        HeldRequestsStub.free(3)
        await c.value
        check(pane.requests?.permissionMode == "load3", "the newest load did not land: \(String(describing: pane.requests?.permissionMode))")
        HeldRequestsStub.free(2)
        await b.value
        HeldRequestsStub.free(1)
        await a.value
        check(pane.requests?.permissionMode == "load3", "an older load replaced the newest one: \(String(describing: pane.requests?.permissionMode))")
        check(pane.requestError == nil, "a superseded load showed an error: \(pane.requestError ?? "")")

        let quiet = SessionState(id: "S", surface: "claude", name: "s", alias: nil, status: "idle", lastActive: nil, queueCount: 0, open: true, current: true, currentReason: nil, capabilities: Capabilities(), readOnly: nil, readOnlyReason: nil)
        let stale = Task { await pane.syncRequests(for: session) }
        await arrivals(5)
        await pane.syncRequests(for: quiet)
        HeldRequestsStub.condition.withLock { HeldRequestsStub.failing = true }
        HeldRequestsStub.free(4)
        await stale.value
        check(pane.requestError == nil && pane.requests == nil, "a load the session no longer needed showed an error: \(pane.requestError ?? "")")

        let failed = Task { await pane.syncRequests(for: waiting) }
        await arrivals(6)
        HeldRequestsStub.free(5)
        await failed.value
        check(pane.requestError != nil, "a load that really failed showed no error")

        HeldRequestsStub.free(6)
        let claimed = Task { await pane.syncRequests(for: session) }
        let superseded = Task { await pane.syncRequests(for: quiet) }
        await claimed.value
        await superseded.value
        check(HeldRequestsStub.held == 7, "the superseded load still reached the computer: \(HeldRequestsStub.held)")
        check(pane.requestError == nil, "a load superseded before its task started showed an error: \(pane.requestError ?? "")")

        HeldRequestsStub.condition.withLock { HeldRequestsStub.failing = false }
        let selected = Task { await pane.syncRequests(for: session) }
        await arrivals(8)
        let other = SessionState(id: "T", surface: "claude", name: "t", alias: nil, status: "busy", lastActive: nil, queueCount: 0, open: true, current: false, currentReason: nil, capabilities: capabilities, readOnly: nil, readOnlyReason: nil)
        let otherQuiet = SessionState(id: "T", surface: "claude", name: "t", alias: nil, status: "idle", lastActive: nil, queueCount: 0, open: true, current: false, currentReason: nil, capabilities: Capabilities(), readOnly: nil, readOnlyReason: nil)
        await pane.syncRequests(for: other)
        await pane.syncRequests(for: otherQuiet)
        HeldRequestsStub.free(7)
        await selected.value
        check(HeldRequestsStub.held == 8, "a session that is not open loaded requests: \(HeldRequestsStub.held)")
        check(pane.requests?.permissionMode == "load7", "a sync for a session that is not open threw away the open one's requests: \(String(describing: pane.requests?.permissionMode))")

        pane.select("T")
        pane.select("S")
        let earlier = Task { await pane.syncRequests(for: session) }
        await arrivals(9)
        pane.select("T")
        pane.select("S")
        HeldRequestsStub.free(8)
        await earlier.value
        check(pane.requests == nil, "a load from an earlier visit landed: \(String(describing: pane.requests?.permissionMode))")
        let current = Task { await pane.syncRequests(for: session) }
        await arrivals(10)
        HeldRequestsStub.free(9)
        await current.value
        check(pane.requests?.permissionMode == "load9", "coming back did not load the requests again: \(String(describing: pane.requests?.permissionMode))")
        let earlierFailing = Task { await pane.syncRequests(for: waiting) }
        await arrivals(11)
        pane.select("T")
        pane.select("S")
        HeldRequestsStub.condition.withLock { HeldRequestsStub.failing = true }
        HeldRequestsStub.free(10)
        await earlierFailing.value
        check(pane.requestError == nil, "a failure from an earlier visit showed: \(pane.requestError ?? "")")
        print("cancelled request load tests passed")
    }

    @MainActor
    static func arrivals(_ count: Int) async {
        for _ in 0..<250 where HeldRequestsStub.held < count { try? await Task.sleep(for: .milliseconds(20)) }
        check(HeldRequestsStub.held == count, "expected \(count) request loads, saw \(HeldRequestsStub.held)")
    }

    static func check(_ condition: Bool, _ message: String) {
        if !condition { fail(message) }
    }

    static func fail(_ message: String) -> Never {
        FileHandle.standardError.write(Data("FAIL: \(message)\n".utf8))
        exit(1)
    }
}
