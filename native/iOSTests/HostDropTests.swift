import XCTest
@testable import Agenthail

@MainActor
final class HostDropTests: XCTestCase {
    private func connectedModel() async throws -> AgenthailIOSModel {
        KeychainStore.removeAll()
        try AgenthailIOSTests.pair("hdrop", "https://drop.tailnet.ts.net", token: "fixture")
        HostDropProtocol.state.reset()
        let configuration = FixtureScope.open(self).configuration([HostDropProtocol.self])
        let model = AgenthailIOSModel(autoConnect: false, session: URLSession(configuration: configuration), drops: .isolated())
        model.tailnetUp = { true }
        model.connect()
        try await eventually("the computer connects with its stream open") { HostDropProtocol.state.streaming && model.snapshot?.sessions.first?.host?.state == "connected" }
        XCTAssertEqual(model.snapshot?.sessions.first?.host?.state, "connected")
        return model
    }

    private func eventually(_ what: String, within limit: Duration = .seconds(20), file: StaticString = #filePath, line: UInt = #line, _ done: () -> Bool) async throws {
        let end = ContinuousClock.now + limit
        while !done(), ContinuousClock.now < end { try await Task.sleep(for: .milliseconds(10)) }
        XCTAssertTrue(done(), "never happened: \(what)", file: file, line: line)
    }

    private func states(of model: AgenthailIOSModel, for duration: Duration, until last: String? = nil) async throws -> [String] {
        var seen: [String] = []
        let clock = ContinuousClock()
        let end = clock.now + duration
        while clock.now < end {
            let state = model.snapshot?.sessions.first?.host?.state ?? "none"
            if seen.last != state { seen.append(state) }
            if state == last { break }
            try await Task.sleep(for: .milliseconds(10))
        }
        return seen
    }

    func testOneFailedProbeAfterAStreamDropDoesNotMarkTheComputerDisconnected() async throws {
        let model = try await connectedModel()
        defer { model.forgetHost("hdrop"); KeychainStore.removeAll() }
        HostDropProtocol.state.failNextProbes(1)
        HostDropProtocol.state.dropStreams()
        let seen = try await states(of: model, for: .seconds(3))
        XCTAssertEqual(seen, ["connected"], "a single failed probe flipped every session: \(seen)")
        XCTAssertTrue(HostDropProtocol.state.streaming, "the stream reconnects")
    }

    func testAProbeThatTimesOutAfterTheWindowStaysHeldAndRecovers() async throws {
        let model = try await connectedModel()
        defer { model.forgetHost("hdrop"); KeychainStore.removeAll() }
        let connection = try XCTUnwrap(model.connection("hdrop"))
        connection.grace.window = 1
        HostDropProtocol.state.failNextProbes(1, after: 1.3)
        HostDropProtocol.state.dropStreams()
        let seen = try await states(of: model, for: .seconds(4))
        XCTAssertEqual(seen, ["connected"], "one slow timed-out probe flipped every session: \(seen)")
        XCTAssertTrue(connection.reachable, "the next probe recovers it")
        XCTAssertNil(model.snapshot?.sessions.first?.unavailableReason)
    }

    func testAComputerThatStaysDownEndsUpShownUnreachableAfterTheWindow() async throws {
        let model = try await connectedModel()
        defer { model.forgetHost("hdrop"); KeychainStore.removeAll() }
        let connection = try XCTUnwrap(model.connection("hdrop"))
        connection.grace.window = 1
        HostDropProtocol.state.setDown(true)
        HostDropProtocol.state.dropStreams()
        try await eventually("the computer is shown unreachable") { model.snapshot?.sessions.first?.host?.state == "unreachable" }
        XCTAssertEqual(model.snapshot?.sessions.first?.host?.state, "unreachable")
        XCTAssertTrue((model.snapshot?.sessions.first?.unavailableReason ?? "").contains("can't be reached"))
    }

    func testAReachabilityProbeTimesOutSoonerThanARequest() async throws {
        let model = try await connectedModel()
        defer { model.forgetHost("hdrop"); KeychainStore.removeAll() }
        let onConnect = HostDropProtocol.state.probeTimeouts.count
        XCTAssertGreaterThan(onConnect, 0, "connecting probes")
        HostDropProtocol.state.dropStreams()
        try await eventually("a dropped stream probes") { HostDropProtocol.state.probeTimeouts.count != onConnect }
        let timeouts = HostDropProtocol.state.probeTimeouts
        XCTAssertGreaterThan(timeouts.count, onConnect, "a dropped stream probes")
        XCTAssertTrue(timeouts.allSatisfy { $0 == AgenthailAPI.probeTimeout }, "probe timeouts: \(timeouts)")
        XCTAssertLessThan(AgenthailAPI.probeTimeout * 2, ConnectionGrace().window, "two probes fail inside the window")
    }

    func testOneFailedProbeWhenReturningToTheForegroundDoesNotMarkTheComputerDisconnected() async throws {
        let model = try await connectedModel()
        defer { model.forgetHost("hdrop"); KeychainStore.removeAll() }
        HostDropProtocol.state.failNextProbes(1)
        model.resumeConnection()
        let seen = try await states(of: model, for: .seconds(3))
        XCTAssertEqual(seen, ["connected"], "a single failed probe on resume flipped every session: \(seen)")
    }

    func testAStreamDropWithAFailedProbeIsReportedOnceToTheComputerWhenItAnswersAgain() async throws {
        let model = try await connectedModel()
        defer { model.forgetHost("hdrop"); KeychainStore.removeAll() }
        let suite = "connection-drops-\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let drops = ConnectionDrops(defaults: defaults, watchesNetwork: false)
        drops.network = NetworkSnapshot(interface: "cellular", vpn: true, expensive: true, constrained: false)
        drops.foregrounded()
        model.connection("hdrop")!.drops = drops
        HostDropProtocol.state.failNextProbes(1)
        HostDropProtocol.state.dropStreams()
        try await eventually("the drop is reported") { !HostDropProtocol.state.dropUploads.isEmpty }
        let upload = try XCTUnwrap(HostDropProtocol.state.dropUploads.first, "the drop was never reported")
        let rows = try XCTUnwrap((try JSONSerialization.jsonObject(with: upload) as? [String: Any])?["drops"] as? [[String: Any]])
        XCTAssertEqual(rows.count, 1, "retries were reported as separate drops: \(rows)")
        let row = rows[0]
        XCTAssertEqual(row["host"] as? String, "hdrop")
        XCTAssertNil(row["via"], "the phone's own link was reported as relayed")
        XCTAssertEqual(row["path"] as? String, "stream")
        XCTAssertEqual(row["firstError"] as? String, "URLError.-1005")
        XCTAssertEqual(row["lastError"] as? String, "URLError.-1001")
        XCTAssertEqual(row["attempts"] as? Int, 2)
        XCTAssertEqual(row["shown"] as? String, "held")
        XCTAssertEqual(row["network"] as? String, "cellular")
        XCTAssertEqual(row["vpn"] as? Bool, true)
        XCTAssertNotNil(row["sinceForegroundMs"])
        XCTAssertNotNil(row["recoveredBy"])
        XCTAssertNotNil((row["startedAt"] as? String).flatMap { try? Date.ISO8601FormatStyle(includingFractionalSeconds: true).parse($0) }, "dates are not RFC 3339")
        try await eventually("the reported drop leaves the queue") { drops.log.closed.isEmpty }
        XCTAssertTrue(drops.log.closed.isEmpty, "a reported drop stayed queued")
    }

    func testAComputerThatStaysDownPastTheGraceIsMarkedUnreachable() async throws {
        let model = try await connectedModel()
        defer { model.forgetHost("hdrop"); KeychainStore.removeAll() }
        model.connection("hdrop")!.grace.window = 1
        HostDropProtocol.state.setDown(true)
        HostDropProtocol.state.dropStreams()
        let seen = try await states(of: model, for: .seconds(4))
        XCTAssertEqual(seen, ["connected", "unreachable"])
        XCTAssertNotNil(model.connection("hdrop")!.connectionError)
    }

    func testARefusedProbeMarksTheComputerUnreachableAtOnce() async throws {
        let model = try await connectedModel()
        defer { model.forgetHost("hdrop"); KeychainStore.removeAll() }
        let grace = try XCTUnwrap(model.connection("hdrop")).grace.window
        HostDropProtocol.state.setUnauthorized(true)
        HostDropProtocol.state.dropStreams()
        let seen = try await states(of: model, for: .seconds(grace / 3), until: "unreachable")
        XCTAssertEqual(seen, ["connected", "unreachable"], "a 401 is not a network blip, so it is shown well inside the \(Int(grace)) s grace")
    }

    func testRepeatedResumesDoNotKeepADownComputerShownConnected() async throws {
        let model = try await connectedModel()
        defer { model.forgetHost("hdrop"); KeychainStore.removeAll() }
        model.connection("hdrop")!.grace.window = 1
        HostDropProtocol.state.setDown(true)
        let clock = ContinuousClock()
        let end = clock.now + .seconds(3)
        while clock.now < end, model.snapshot?.sessions.first?.host?.state != "unreachable" {
            model.resumeConnection()
            try await Task.sleep(for: .milliseconds(150))
        }
        XCTAssertEqual(model.snapshot?.sessions.first?.host?.state, "unreachable", "resuming again and again must not extend the grace")
    }

    func testARecoveredStreamRestoresRealReachabilityEvenIfItsRefreshFails() async throws {
        let model = try await connectedModel()
        defer { model.forgetHost("hdrop"); KeychainStore.removeAll() }
        let connection = try XCTUnwrap(model.connection("hdrop"))
        HostDropProtocol.state.setDown(true)
        HostDropProtocol.state.dropStreams()
        try await eventually("the computer is held") { connection.holding }
        XCTAssertTrue(connection.holding)
        XCTAssertFalse(connection.reachable)
        HostDropProtocol.state.setSnapshotFails(true)
        HostDropProtocol.state.setDown(false)
        try await eventually("the stream reconnects") { HostDropProtocol.state.streaming }
        try await eventually("the hold ends") { !connection.holding }
        XCTAssertTrue(connection.reachable, "an open event stream is real contact")
        XCTAssertFalse(connection.holding)
    }

    func testAProbeThatAnswersWhileTheSnapshotTimesOutEndsUpShownUnreachable() async throws {
        let model = try await connectedModel()
        defer { model.forgetHost("hdrop"); KeychainStore.removeAll() }
        let connection = try XCTUnwrap(model.connection("hdrop"))
        connection.grace.window = 1
        HostDropProtocol.state.setSnapshotTimesOut(true)
        model.resumeConnection()
        try await eventually("the computer is shown unreachable") { model.snapshot?.sessions.first?.host?.state == "unreachable" }
        XCTAssertEqual(model.snapshot?.sessions.first?.host?.state, "unreachable", "answering probes kept a computer that serves nothing shown connected")
        XCTAssertTrue((model.connectionError ?? "").hasPrefix("Didn't answer within"), "the reason: \(model.connectionError ?? "nil")")
    }

    func testAStreamThatReportsConnectedAfterAReconnectCancelledItDoesNotHoldTheComputerConnected() async throws {
        let model = try await connectedModel()
        defer { model.forgetHost("hdrop"); KeychainStore.removeAll() }
        let connection = try XCTUnwrap(model.connection("hdrop"))
        connection.grace.window = 1
        HostDropProtocol.state.setSnapshotTimesOut(true)
        model.resumeConnection()
        let cancelledStream = Task { await connection.eventStreamConnected() }
        cancelledStream.cancel()
        await cancelledStream.value
        try await eventually("the computer is shown unreachable") { model.snapshot?.sessions.first?.host?.state == "unreachable" }
        XCTAssertEqual(model.snapshot?.sessions.first?.host?.state, "unreachable", "a cancelled stream's late connect kept a computer that serves nothing shown connected")
    }

    func testAReconnectDuringAStreamProbeDoesNotShowTheComputerUnreachable() async throws {
        let model = try await connectedModel()
        defer { model.forgetHost("hdrop"); KeychainStore.removeAll() }
        let asked = HostDropProtocol.state.probeTimeouts.count
        HostDropProtocol.state.holdNextProbes(2, for: 0.5)
        HostDropProtocol.state.dropStreams()
        try await eventually("the dropped stream probes") { HostDropProtocol.state.probeTimeouts.count > asked }
        model.resumeConnection()
        let seen = try await states(of: model, for: .seconds(2))
        XCTAssertEqual(seen, ["connected"], "the probe a reconnect cancelled was counted as the computer failing: \(seen)")
        XCTAssertNil(model.connectionError)
    }

    func testAServerErrorAfterATimeoutIsNotBlamedOnTheNetwork() async throws {
        let model = try await connectedModel()
        defer { model.forgetHost("hdrop"); KeychainStore.removeAll() }
        let connection = try XCTUnwrap(model.connection("hdrop"))
        connection.grace.window = 0.2
        model.tailnetUp = { false }
        HostDropProtocol.state.setSnapshotTimesOut(true)
        model.resumeConnection()
        try await eventually("the error says Tailscale is off") { model.connectionError == HostProblem.tailnetOff }
        XCTAssertEqual(model.connectionError, HostProblem.tailnetOff)
        HostDropProtocol.state.setSnapshotTimesOut(false)
        HostDropProtocol.state.setSnapshotFails(true)
        model.resumeConnection()
        try await eventually("the Tailscale diagnosis clears") { model.connectionError != HostProblem.tailnetOff }
        XCTAssertNotEqual(model.connectionError, HostProblem.tailnetOff, "an HTTP error kept the earlier network diagnosis")
        XCTAssertNil(connection.problem)
    }

    func testAFailureAfterALongAbsenceIsShownAtOnce() async throws {
        let model = try await connectedModel()
        defer { model.forgetHost("hdrop"); KeychainStore.removeAll() }
        let connection = try XCTUnwrap(model.connection("hdrop"))
        model.setAppActive(false)
        try await Task.sleep(for: .milliseconds(100))
        connection.grace.window = 0.05
        HostDropProtocol.state.setDown(true)
        model.setAppActive(true)
        connection.grace.window = 30
        model.resumeConnection()
        let seen = try await states(of: model, for: .seconds(2))
        XCTAssertEqual(seen, ["connected", "unreachable"])
        XCTAssertFalse(connection.holding, "contact from before the absence held the computer")
        XCTAssertEqual(model.connectionError, "The connection dropped.")
        model.tailnetUp = { false }
        model.resumeConnection()
        try await eventually("the error says Tailscale is off") { model.connectionError == HostProblem.tailnetOff }
        XCTAssertEqual(model.connectionError, HostProblem.tailnetOff, "a tailnet computer failing with Tailscale off says so once")
    }

    func testSubagentsThatFailedWhileHeldReloadOnceAndDoNotLoop() async throws {
        let model = try await connectedModel()
        defer { model.forgetHost("hdrop"); KeychainStore.removeAll() }
        let connection = try XCTUnwrap(model.connection("hdrop"))
        var parent = try XCTUnwrap(model.snapshot?.sessions.first)
        parent.hiddenSubagents = SubagentRollup(count: 1, working: 0)
        await model.loadSubagents(of: parent)
        XCTAssertNil(model.fetchedSubagents.errors[parent.id])

        HostDropProtocol.state.setDown(true)
        HostDropProtocol.state.dropStreams()
        try await eventually("the computer is held") { connection.holding }
        await model.loadSubagents(of: parent)
        XCTAssertNotNil(model.fetchedSubagents.errors[parent.id])

        HostDropProtocol.state.setSubagentsFail(true)
        let failed = model.fetchedSubagents.revision(parent.id)
        HostDropProtocol.state.setDown(false)
        try await eventually("recovery reloads the failed list") { model.fetchedSubagents.revision(parent.id) != failed }
        XCTAssertNotEqual(model.fetchedSubagents.revision(parent.id), failed, "recovery reloads the failed list")

        await model.loadSubagents(of: parent)
        XCTAssertNotNil(model.fetchedSubagents.errors[parent.id])
        let settled = model.fetchedSubagents.revision(parent.id)
        for _ in 0..<3 { _ = await model.refresh(); try await Task.sleep(for: .milliseconds(100)) }
        XCTAssertEqual(model.fetchedSubagents.revision(parent.id), settled, "a list failing on a reachable computer is not refetched in a loop")
    }

    func testASendDuringTheGraceWaitsForAnAnswer() async throws {
        let model = try await connectedModel()
        defer { model.forgetHost("hdrop"); KeychainStore.removeAll() }
        let listed = try XCTUnwrap(model.snapshot?.sessions.first)
        await model.loadSession(listed.id)
        XCTAssertEqual(model.selectedDetail?.session.id, listed.id)
        HostDropProtocol.state.setDown(true)
        HostDropProtocol.state.dropStreams()
        try await Task.sleep(for: .milliseconds(200))
        let session = try XCTUnwrap(model.snapshot?.sessions.first)
        XCTAssertEqual(session.host?.state, "connected")
        XCTAssertNil(model.connectionState(for: session.id).error, "the held computer raises no banner")
        model.composerSession.composer = "Keep the regression test"
        model.composerSession.send(to: session)
        try await eventually("the send waits unconfirmed") { model.composerSession.pendingSends[session.id]?.first?.unconfirmed == true }
        XCTAssertEqual(model.deliveryStatus[session.id], "Not confirmed yet · retrying")
        XCTAssertEqual(model.composerSession.composer, "", "it may have arrived, so it waits instead of coming back")
    }

    func testTheInboxAsksAComputerHeldThroughTheGraceAndReportsItsOwnError() async throws {
        let model = try await connectedModel()
        defer { model.forgetHost("hdrop"); KeychainStore.removeAll() }
        HostDropProtocol.state.setDown(true)
        HostDropProtocol.state.dropStreams()
        let connection = try XCTUnwrap(model.connection("hdrop"))
        try await eventually("the computer stops being reachable") { !connection.reachable }
        XCTAssertTrue(connection.holding && !connection.reachable, "the computer is held through the grace")
        do {
            _ = try await model.inboxPage()
            XCTFail("a down computer answered the inbox")
        } catch AgenthailAPIError.unavailable(let message) {
            XCTFail("the inbox refused a computer shown connected without asking it: \(message)")
        } catch {
            XCTAssertTrue(error is URLError, "the inbox reports the computer's own error, got \(error)")
        }
    }

    func testSearchAndNewSessionsKeepAComputerHeldThroughTheGrace() async throws {
        let model = try await connectedModel()
        defer { model.forgetHost("hdrop"); KeychainStore.removeAll() }
        HostDropProtocol.state.setDown(true)
        HostDropProtocol.state.dropStreams()
        let connection = try XCTUnwrap(model.connection("hdrop"))
        try await eventually("the computer stops being reachable") { !connection.reachable }
        XCTAssertTrue(connection.holding && !connection.reachable, "the computer is held through the grace")
        XCTAssertEqual(model.creationHosts.first { $0.id == "hdrop" }?.state, "connected", "new sessions stopped offering a computer shown connected")
        await model.searchSessions("regression")
        XCTAssertTrue((model.searchError ?? "").contains(connection.name), "search skipped a computer shown connected instead of reporting its error: \(model.searchError ?? "nil")")
    }
}

final class HostDropProtocol: URLProtocol, @unchecked Sendable {
    final class State: @unchecked Sendable {
        private let lock = NSLock()
        private var open: [HostDropProtocol] = []
        private var failing = 0
        private var failureDelay: TimeInterval = 0
        private var timeouts: [TimeInterval] = []
        private var downNow = false
        private var refused = false
        private var snapshotsFail = false
        private var snapshotsTimeOut = false
        private var subagentsFail = false
        private var probeHold: TimeInterval = 0
        private var heldProbes = 0
        private var drops: [Data] = []
        func reset() { lock.withLock { open = []; failing = 0; failureDelay = 0; timeouts = []; downNow = false; refused = false; snapshotsFail = false; snapshotsTimeOut = false; subagentsFail = false; probeHold = 0; heldProbes = 0; drops = [] } }
        func postedDrops(_ body: Data) { lock.withLock { drops.append(body) } }
        var dropUploads: [Data] { lock.withLock { drops } }
        func setSnapshotFails(_ value: Bool) { lock.withLock { snapshotsFail = value } }
        func setSnapshotTimesOut(_ value: Bool) { lock.withLock { snapshotsTimeOut = value } }
        func timesOut(snapshotFor query: String?) -> Bool { lock.withLock { snapshotsTimeOut && query?.contains("parentId") != true } }
        func setSubagentsFail(_ value: Bool) { lock.withLock { subagentsFail = value } }
        func fails(snapshotFor query: String?) -> Bool {
            lock.withLock { (query?.contains("parentId") == true) ? subagentsFail : snapshotsFail }
        }
        func setDown(_ value: Bool) { lock.withLock { downNow = value } }
        func setUnauthorized(_ value: Bool) { lock.withLock { refused = value } }
        var down: Bool { lock.withLock { downNow } }
        var unauthorized: Bool { lock.withLock { refused } }
        var streaming: Bool { lock.withLock { !open.isEmpty } }
        func failNextProbes(_ count: Int, after delay: TimeInterval = 0) { lock.withLock { failing = count; failureDelay = delay } }
        var probeFailureDelay: TimeInterval { lock.withLock { failureDelay } }
        func sawProbe(timeout: TimeInterval) { lock.withLock { timeouts.append(timeout) } }
        var probeTimeouts: [TimeInterval] { lock.withLock { timeouts } }
        func holdNextProbes(_ count: Int, for delay: TimeInterval) { lock.withLock { heldProbes = count; probeHold = delay } }
        func takeProbeHold() -> TimeInterval { lock.withLock { guard heldProbes > 0 else { return 0 }; heldProbes -= 1; return probeHold } }
        func takeProbeFailure() -> Bool { lock.withLock { guard failing > 0 else { return false }; failing -= 1; return true } }
        func opened(_ stream: HostDropProtocol) { lock.withLock { open.append(stream) } }
        func closed(_ stream: HostDropProtocol) { lock.withLock { open.removeAll { $0 === stream } } }
        func dropStreams() {
            let dropped = lock.withLock { defer { open = [] }; return open }
            for stream in dropped { stream.served { stream.client?.urlProtocol(stream, didFailWithError: URLError(.networkConnectionLost)) } }
        }
    }
    static let state = State()
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() { served(answer) }

    private func answer() {
        let path = request.url!.path
        if Self.state.down {
            client?.urlProtocol(self, didFailWithError: URLError(.networkConnectionLost))
            return
        }
        if Self.state.unauthorized {
            client?.urlProtocol(self, didReceive: HTTPURLResponse(url: request.url!, statusCode: 401, httpVersion: nil, headerFields: ["Content-Type": "application/json"])!, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: Data(#"{"error":{"message":"This device is no longer paired."}}"#.utf8))
            client?.urlProtocolDidFinishLoading(self)
            return
        }
        if answeredProjectActivity() { return }
        if path == "/api/v1/events" {
            Self.state.opened(self)
            client?.urlProtocol(self, didReceive: HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: ["Content-Type": "text/event-stream"])!, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: Data(": connected\n\n".utf8))
            return
        }
        if path == "/api/v1/snapshot", Self.state.timesOut(snapshotFor: request.url!.query) {
            client?.urlProtocol(self, didFailWithError: URLError(.timedOut))
            return
        }
        if path == "/api/v1/snapshot", Self.state.fails(snapshotFor: request.url!.query) {
            client?.urlProtocol(self, didReceive: HTTPURLResponse(url: request.url!, statusCode: 500, httpVersion: nil, headerFields: ["Content-Type": "application/json"])!, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: Data(#"{"error":{"message":"busy"}}"#.utf8))
            client?.urlProtocolDidFinishLoading(self)
            return
        }
        if path == "/api/v1/device/connection-drops" {
            Self.state.postedDrops(request.httpBody ?? request.httpBodyStream.map(Self.read) ?? Data())
        }
        if path == "/api/v1/version" {
            Self.state.sawProbe(timeout: request.timeoutInterval)
        }
        if path == "/api/v1/version", Self.state.takeProbeFailure() {
            later(Self.state.probeFailureDelay) { [self] in
                client?.urlProtocol(self, didFailWithError: URLError(.timedOut))
            }
            return
        }
        if path == "/api/v1/version" {
            let hold = Self.state.takeProbeHold()
            if hold > 0 {
                later(hold) { [self] in
                    client?.urlProtocol(self, didReceive: HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: nil, headerFields: ["Content-Type": "application/json"])!, cacheStoragePolicy: .notAllowed)
                    client?.urlProtocol(self, didLoad: Data(#"{"protocol":2,"minimumProtocol":1,"maximumProtocol":2}"#.utf8))
                    client?.urlProtocolDidFinishLoading(self)
                }
                return
            }
        }
        let body: String
        switch path {
        case "/api/v1/version": body = #"{"protocol":2,"minimumProtocol":1,"maximumProtocol":2}"#
        case "/api/v1/snapshot": body = PreviewOrder.withView(SessionPreview.snapshotJSON)
        case "/api/v1/session": body = SessionPreview.detailJSON
        default: body = "{}"
        }
        client?.urlProtocol(self, didReceive: HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: nil, headerFields: ["Content-Type": "application/json"])!, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(body.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }
    override func stopLoading() { Self.state.closed(self) }

    private static func read(_ stream: InputStream) -> Data {
        stream.open()
        defer { stream.close() }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 4096)
        while stream.hasBytesAvailable {
            let count = stream.read(&buffer, maxLength: buffer.count)
            guard count > 0 else { break }
            data.append(buffer, count: count)
        }
        return data
    }
}
