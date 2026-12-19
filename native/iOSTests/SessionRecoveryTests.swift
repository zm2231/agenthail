import XCTest
@testable import Agenthail

@MainActor
final class SessionRecoveryTests: XCTestCase {
    func testReconnectReplacesStaleSnapshotAndRefreshesSelectedSession() async throws {
        RecoveryProtocol.state.reset()
        let model = makeModel()
        await model.loadSession("computer::demo")
        RecoveryProtocol.state.configure(stale: true)
        let staleResult = await model.refresh()
        XCTAssertTrue(staleResult)
        XCTAssertEqual(model.connectionError, "Showing cached data. Agent catalog refresh failed")
        let before = RecoveryProtocol.state.sessionReads
        RecoveryProtocol.state.configure(stale: false)
        await model.connection("computer")!.eventStreamConnected()
        XCTAssertNil(model.connectionError)
        XCTAssertFalse(model.reconnecting)
        XCTAssertEqual(RecoveryProtocol.state.sessionReads, before + 1)
        XCTAssertEqual(model.selectedDetail?.session.id, "computer::demo")
        XCTAssertEqual(model.snapshot?.daemon.stale, false)
    }

    func testDismissingAWaitRereadsTheOpenSession() async throws {
        RecoveryProtocol.state.reset()
        let model = makeModel()
        await model.loadSession("computer::demo")
        let before = RecoveryProtocol.state.sessionReads
        var wait = DecisionItem(group: .stopped, sessionId: "computer::demo", projectId: nil, kind: "turn", reason: "Which org to install into", answerable: false)
        wait.hostID = "computer"
        await model.dismissWait(wait)
        XCTAssertEqual(RecoveryProtocol.state.actionCount, 1, "the wait is dismissed")
        XCTAssertEqual(RecoveryProtocol.state.sessionReads, before + 1, "and the open session is read again, so its header drops Needs you")
    }

    func testStaleSnapshotWithoutARefreshErrorSaysItShowsCachedData() async throws {
        RecoveryProtocol.state.reset()
        let model = makeModel()
        RecoveryProtocol.state.configure(stale: true)
        RecoveryProtocol.state.dropRefreshError()
        let refreshed = await model.refresh()
        XCTAssertTrue(refreshed)
        XCTAssertEqual(model.connectionError, "Showing cached data. The computer could not refresh its agents.")
    }

    @MainActor
    func testOlderPageDoesNotMoveActiveJournalCursor() async throws {
        RecoveryProtocol.state.reset()
        let model = makeModel()
        model.selectedSessionID = "computer::demo"
        await model.refreshSession("computer::demo")
        XCTAssertEqual(model.sessionStreamCursor, 2048)
        await model.loadOlderActivity()
        XCTAssertEqual(model.sessionStreamCursor, 2048)
    }

    func testHistoryGapKeepsCurrentPageAndStopsRepeatingCursor() async throws {
        RecoveryProtocol.state.reset()
        let model = makeModel()
        model.selectedSessionID = "computer::demo"
        await model.refreshSession("computer::demo")
        let currentItems = model.selectedDetail?.timeline?.items ?? []
        let before = RecoveryProtocol.state.sessionReads
        RecoveryProtocol.state.configure(historyGap: true)

        await model.loadOlderActivity()

        XCTAssertEqual(model.selectedDetail?.timeline?.items, currentItems)
        XCTAssertNil(model.activityCursor)
        XCTAssertTrue(model.olderActivityError?.contains("no longer retained") == true)
        XCTAssertTrue(model.olderActivityError?.contains("Current activity is still available here") == true)
        XCTAssertTrue(model.olderActivityError?.contains("no new session is needed") == true)
        RecoveryProtocol.state.configure(historyGap: false)
        await model.loadOlderActivity()
        XCTAssertEqual(RecoveryProtocol.state.sessionReads, before + 1)
    }

    @MainActor
    func testCatalogEpochResetsCursorToCurrentSnapshot() async throws {
        RecoveryProtocol.state.reset()
        let model = makeModel()
        RecoveryProtocol.state.configureCatalog(epoch: "epoch-a", sequence: 41)
        let firstRefresh = await model.refresh()
        XCTAssertTrue(firstRefresh)
        XCTAssertEqual(model.connection("computer")!.catalogStreamCursor, 41)
        RecoveryProtocol.state.configureCatalog(epoch: "epoch-b", sequence: 2)
        let secondRefresh = await model.refresh()
        XCTAssertTrue(secondRefresh)
        XCTAssertEqual(model.connection("computer")!.catalogStreamCursor, 2)
    }

    @MainActor
    func testUnknownSurfaceHealthRefreshesFreshSnapshotOnce() async throws {
        RecoveryProtocol.state.reset()
        let model = makeModel()
        let initialRefresh = await model.refresh()
        XCTAssertTrue(initialRefresh)
        let before = RecoveryProtocol.state.freshSnapshotReads
        let event = try JSONDecoder().decode(CatalogStreamEvent.self, from: Data(#"{"stream":"catalog","seq":1,"type":"surface.health","data":{"surface":"new-surface","health":"unavailable","detail":"discovery failed"}}"#.utf8))

        await model.connection("computer")!.receiveCatalog([event])

        XCTAssertEqual(RecoveryProtocol.state.freshSnapshotReads, before + 1)
    }

    func testQueuedReceiptFollowsCancellationWithoutResending() async throws {
        RecoveryProtocol.state.reset()
        let model = makeModel()
        try await sendQueuedInstruction(model)
        XCTAssertEqual(model.deliveryStatus["computer::demo"], "Queued for demo; sends when current turn ends.")
        XCTAssertEqual(model.deliveryIDs["computer::demo"], 42)
        RecoveryProtocol.state.configure(queueStatus: "canceled", evidence: "canceled")
        await model.connection("computer")!.eventStreamConnected()
        XCTAssertEqual(model.deliveryStatus["computer::demo"], "Instruction canceled.")
        XCTAssertEqual(RecoveryProtocol.state.actionCount, 1)
    }

    func testDeliveryRefreshFailurePreservesReceiptWithoutResending() async throws {
        RecoveryProtocol.state.reset()
        let model = makeModel()
        try await sendQueuedInstruction(model)
        RecoveryProtocol.state.configure(queueFailure: true)
        await model.refreshSession("computer::demo")
        XCTAssertEqual(model.deliveryStatus["computer::demo"], "Queued for demo; sends when current turn ends.")
        RecoveryProtocol.state.configure(queueStatus: "dead", evidence: "unknown", queueFailure: false)
        await model.refreshSession("computer::demo")
        XCTAssertEqual(model.deliveryStatus["computer::demo"], "Submitted to demo.")
        XCTAssertEqual(RecoveryProtocol.state.actionCount, 1)
    }

    func testMissingOrUnrecognizedQueueRowPreservesReceiptWithoutResending() async throws {
        RecoveryProtocol.state.reset()
        let model = makeModel()
        try await sendQueuedInstruction(model)
        RecoveryProtocol.state.configure(queueMissing: true)
        await model.refreshSession("computer::demo")
        XCTAssertEqual(model.deliveryStatus["computer::demo"], "Queued for demo; sends when current turn ends.")
        RecoveryProtocol.state.configure(evidence: "future-evidence", queueMissing: false)
        await model.refreshSession("computer::demo")
        XCTAssertEqual(model.deliveryStatus["computer::demo"], "Queued for demo; sends when current turn ends.")
        RecoveryProtocol.state.configure(evidence: "delivered")
        await model.refreshSession("computer::demo")
        XCTAssertEqual(model.deliveryStatus["computer::demo"], "Sent to demo.")
        XCTAssertEqual(RecoveryProtocol.state.actionCount, 1)
    }

    func testHistoricalDeadReceiptsStopDemandingReviewButKeepUnknownTruth() async throws {
        RecoveryProtocol.state.reset()
        let model = makeModel()
        try await sendQueuedInstruction(model)
        RecoveryProtocol.state.configure(queueStatus: "dead", queueHistorical: false, evidence: "unknown")
        await model.refreshSession("computer::demo")
        XCTAssertEqual(model.deliveryStatus["computer::demo"], "Submitted to demo.")
        RecoveryProtocol.state.configure(queueHistorical: true)
        await model.refreshSession("computer::demo")
        XCTAssertEqual(model.deliveryStatus["computer::demo"], "Delivery was never confirmed. Review it in Inbox history.")
        XCTAssertEqual(RecoveryProtocol.state.actionCount, 1)
    }

    func testHistoricalKnownFailureReceiptStopsDemandingReview() async throws {
        RecoveryProtocol.state.reset()
        let model = makeModel()
        try await sendQueuedInstruction(model)
        RecoveryProtocol.state.configure(queueStatus: "dead", queueHistorical: true, evidence: "failed")
        await model.refreshSession("computer::demo")
        XCTAssertEqual(model.deliveryStatus["computer::demo"], "Delivery failed. Review it in Inbox history.")
        XCTAssertEqual(RecoveryProtocol.state.actionCount, 1)
    }

    func testAFailedQueuedDeliveryShowsTheDaemonsReason() async throws {
        RecoveryProtocol.state.reset()
        let model = makeModel()
        try await sendQueuedInstruction(model)
        RecoveryProtocol.state.configure(queueStatus: "dead", queueHistorical: false, evidence: "failed", lastError: "Claude dropped this message without passing it to the model.")
        await model.refreshSession("computer::demo")
        XCTAssertEqual(model.deliveryStatus["computer::demo"], "Claude dropped this message without passing it to the model. Review it in Inbox before retrying.")
        RecoveryProtocol.state.configure(queueHistorical: true)
        await model.refreshSession("computer::demo")
        XCTAssertEqual(model.deliveryStatus["computer::demo"], "Claude dropped this message without passing it to the model. Review it in Inbox history.")
    }

    private func sendQueuedInstruction(_ model: AgenthailIOSModel) async throws {
        await model.loadSession("computer::demo")
        _ = await model.refresh()
        model.composerSession.composer = "Keep the regression test"
        model.composerSession.send(to: model.snapshot!.sessions[0])
        for _ in 0..<100 where model.composerSession.sendingSessionIDs.contains("computer::demo") { try await Task.sleep(for: .milliseconds(10)) }
        XCTAssertFalse(model.composerSession.sendingSessionIDs.contains("computer::demo"))
    }

    private func makeModel() -> AgenthailIOSModel {
        let configuration = FixtureScope.open(self).configuration([RecoveryProtocol.self])
        return AgenthailIOSModel(api: AgenthailAPI(baseURL: URL(string: "https://fixture.invalid")!, token: "fixture", session: URLSession(configuration: configuration)))
    }
}

private final class RecoveryProtocol: URLProtocol, @unchecked Sendable {
    final class State: @unchecked Sendable {
        private let lock = NSLock()
        private var stale = false
        private var refreshError: String? = "Agent catalog refresh failed"
        private var queueStatus = "pending"
        private var queueHistorical: Bool?
        private var evidence: String?
        private var lastError: String?
        private var queueFailure = false
        private var queueMissing = false
        private var historyGap = false
        private var catalogEpoch: String?
        private var catalogSequence: UInt64?
        private var reads = 0
        private var actions = 0
        private var actionHistory: [String] = []
        private var freshSnapshots = 0
        var sessionReads: Int { lock.withLock { reads } }
        var actionCount: Int { lock.withLock { actions } }
        var actionNames: [String] { lock.withLock { actionHistory } }
        var freshSnapshotReads: Int { lock.withLock { freshSnapshots } }
        func reset() { lock.withLock { stale = false; refreshError = "Agent catalog refresh failed"; queueStatus = "pending"; queueHistorical = nil; evidence = nil; lastError = nil; queueFailure = false; queueMissing = false; historyGap = false; catalogEpoch = nil; catalogSequence = nil; reads = 0; actions = 0; actionHistory = []; freshSnapshots = 0 } }
        func configure(stale: Bool? = nil, queueStatus: String? = nil, queueHistorical: Bool? = nil, evidence: String? = nil, lastError: String? = nil, queueFailure: Bool? = nil, queueMissing: Bool? = nil, historyGap: Bool? = nil) {
            lock.withLock {
                if let stale { self.stale = stale }
                if let queueStatus { self.queueStatus = queueStatus }
                if let queueHistorical { self.queueHistorical = queueHistorical }
                if let evidence { self.evidence = evidence }
                if let lastError { self.lastError = lastError }
                if let queueFailure { self.queueFailure = queueFailure }
                if let queueMissing { self.queueMissing = queueMissing }
                if let historyGap { self.historyGap = historyGap }
            }
        }
        func recordAction(_ request: URLRequest) {
            guard let body = request.httpBody,
                  let object = try? JSONSerialization.jsonObject(with: body) as? [String: Any],
                  let action = object["action"] as? String else { return }
            lock.withLock { actionHistory.append(action) }
        }
        func dropRefreshError() { lock.withLock { refreshError = nil } }
        func configureCatalog(epoch: String, sequence: UInt64) { lock.withLock { catalogEpoch = epoch; catalogSequence = sequence } }
        func recordFreshSnapshot() { lock.withLock { freshSnapshots += 1 } }
        func response(path: String, olderPage: Bool = false) -> (Int, String) {
            lock.withLock {
                switch path {
                case "/api/v1/session":
                    reads += 1
                    if olderPage && historyGap { return (409, #"{"error":{"code":"history_gap","message":"Older history is no longer retained."}}"#) }
                    var object = try! JSONSerialization.jsonObject(with: Data(SessionPreview.detailJSON.utf8)) as! [String: Any]
                    if olderPage { object["journalSeq"] = 1 }
                    return (200, String(data: try! JSONSerialization.data(withJSONObject: object), encoding: .utf8)!)
                case "/api/v1/snapshot":
                    var snapshot = try! JSONSerialization.jsonObject(with: Data(SessionPreview.snapshotJSON.utf8)) as! [String: Any]
                    var daemon: [String: Any] = ["running": true, "stale": stale]
                    if let refreshError { daemon["refreshError"] = refreshError }
                    snapshot["daemon"] = daemon
                    if let catalogEpoch { snapshot["hostEpoch"] = catalogEpoch }
                    if let catalogSequence { snapshot["catalogSeq"] = catalogSequence }
                    return (200, String(data: try! JSONSerialization.data(withJSONObject: snapshot), encoding: .utf8)!)
                case "/api/v1/actions":
                    actions += 1
                    return (200, #"{"ok":true,"result":{"deliveryId":42,"evidence":"queued","queueId":7}}"#)
                case "/api/v1/queue":
                    if queueFailure { return (503, #"{"error":{"message":"Queue unavailable"}}"#) }
                    if queueMissing { return (200, #"{"items":[]}"#) }
                    var fields = ""
                    if let queueHistorical { fields += ",\"historical\":\(queueHistorical)" }
                    if let lastError { fields += ",\"lastError\":\"\(lastError)\"" }
                    fields += ",\"evidence\":\"\(evidence ?? (queueStatus == "pending" || queueStatus == "inflight" ? "queued" : queueStatus))\""
                    return (200, "{\"items\":[{\"id\":7,\"sessionId\":\"demo\",\"target\":\"demo\",\"message\":\"Keep the regression test\",\"status\":\"\(queueStatus)\",\"attempts\":0,\"queuedAt\":\"2026-09-12T04:00:00.000000000Z\"\(fields)}]}")
                default: return (404, "{}")
                }
            }
        }
    }
    static let state = State()
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() { served(answer) }

    private func answer() {
        if answeredProjectActivity() { return }
        Self.state.recordAction(request)
        let olderPage = URLComponents(url: request.url!, resolvingAgainstBaseURL: false)?.queryItems?.contains { $0.name == "timelineBefore" } == true
        if request.url?.path == "/api/v1/snapshot",
           URLComponents(url: request.url!, resolvingAgainstBaseURL: false)?.queryItems?.contains(where: { $0.name == "fresh" && $0.value == "1" }) == true {
            Self.state.recordFreshSnapshot()
        }
        let (status, body) = Self.state.response(path: request.url!.path, olderPage: olderPage)
        client?.urlProtocol(self, didReceive: HTTPURLResponse(url: request.url!, statusCode: status, httpVersion: nil, headerFields: ["Content-Type": "application/json"])!, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(body.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }
    override func stopLoading() {}
}
