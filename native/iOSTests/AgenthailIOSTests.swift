import XCTest
@testable import Agenthail

final class AgenthailIOSTests: XCTestCase {
    func testGoalDurationFormatsElapsedCounters() {
        XCTAssertEqual(formatGoalDuration(7), "7s")
        XCTAssertEqual(formatGoalDuration(125), "2m 5s")
        XCTAssertEqual(formatGoalDuration(3720), "1h 2m")
    }

    func testGoalStatusesRequiringAttentionShowNeedsYou() throws {
        for status in ["blocked", "usageLimited", "budgetLimited"] {
            let goal = try JSONDecoder().decode(GoalState.self, from: Data("{\"objective\":\"Ship\",\"status\":\"\(status)\"}".utf8))
            XCTAssertEqual(goal.displayStatus, "Needs you")
            XCTAssertTrue(goal.needsAttention)
        }
        let active = try JSONDecoder().decode(GoalState.self, from: Data(#"{"objective":"Ship","status":"active"}"#.utf8))
        XCTAssertEqual(active.displayStatus, "Active")
        XCTAssertFalse(active.needsAttention)
    }
    func testContextStateUsesTokensWhenWindowIsUnknownOrExceeded() throws {
        let unknown = try JSONDecoder().decode(ContextState.self, from: Data(#"{"usedTokens":250000,"contextWindow":0,"compacting":false,"compactionCount":0,"contextWindowSource":"unknown"}"#.utf8))
        XCTAssertNil(unknown.fraction)

        let exceeded = try JSONDecoder().decode(ContextState.self, from: Data(#"{"usedTokens":250000,"contextWindow":200000,"compacting":false,"compactionCount":0,"windowEstimated":true}"#.utf8))
        XCTAssertNil(exceeded.fraction)

        let configured = try JSONDecoder().decode(ContextState.self, from: Data(#"{"usedTokens":250000,"contextWindow":1000000,"compacting":false,"compactionCount":0,"contextWindowSource":"configured"}"#.utf8))
        XCTAssertEqual(configured.fraction ?? -1, 0.25, accuracy: 0.0001)
    }

    func testEmptyEventStreamMarksConnectionHealthy() async throws {
        let configuration = FixtureScope.open(self).configuration([EmptyEventStreamURLProtocol.self])
        let api = AgenthailAPI(baseURL: URL(string: "https://mac.tailnet.ts.net")!, token: "token", session: URLSession(configuration: configuration))
        let probe = EventConnectionProbe()
        do {
            try await api.streamEvents(
                after: 0,
                onConnected: { await probe.markConnected() },
                onEvent: { _ in await probe.markEvent() }
            )
            XCTFail("closed event stream unexpectedly returned")
        } catch AgenthailAPIError.streamClosed {
        }
        let result = await probe.result()
        XCTAssertTrue(result.connected)
        XCTAssertEqual(result.events, 0)
    }

    func testCatalogStreamDecodesItsIndependentCursorEvent() async throws {
        let configuration = FixtureScope.open(self).configuration([CatalogEventStreamURLProtocol.self])
        let api = AgenthailAPI(baseURL: URL(string: "https://mac.tailnet.ts.net")!, token: "token", session: URLSession(configuration: configuration))
        let probe = CatalogConnectionProbe()
        do {
            try await api.streamCatalog(after: 41, onConnected: { await probe.markConnected() }, onEvent: { event in await probe.mark(event) })
            XCTFail("closed catalog stream unexpectedly returned")
        } catch AgenthailAPIError.streamClosed {
        }
        let result = await probe.result()
        XCTAssertTrue(result.connected)
        XCTAssertEqual(result.sequence, 42)
        XCTAssertEqual(result.type, "session.upserted")
    }

    @MainActor
    func testCatalogDeltaUpdatesKnownSessionWithoutSnapshotRead() async throws {
        let model = Self.computerModel()
        model.setHostSnapshot(try JSONDecoder().decode(DashboardSnapshot.self, from: Data(SessionPreview.snapshotJSON.utf8)))
        let computer = try XCTUnwrap(model.connection("computer"))
        let event = try JSONDecoder().decode(CatalogStreamEvent.self, from: Data(#"{"stream":"catalog","seq":42,"type":"session.upserted","data":{"session":{"id":"demo","surface":"codex","name":"Updated","cwd":"/updated","status":"busy","lastActive":"2026-10-03T12:00:00Z","queueCount":0,"open":true,"current":true,"capabilities":{"send":true,"stream":true,"reply":true,"goal":false,"compact":false,"model":false,"interrupt":false,"steer":false}}}}"#.utf8))
        await computer.receiveCatalog([event])
        let updated = model.snapshot?.sessions.first { $0.id == "computer::demo" }
        XCTAssertEqual(updated?.name, "Updated")
        XCTAssertEqual(updated?.status, "busy")
        XCTAssertEqual(updated?.cwd, "/updated")
    }

    @MainActor
    func testCatalogHealthAndDuplicateEventsApplyLocally() async throws {
        let model = Self.computerModel()
        model.setHostSnapshot(try JSONDecoder().decode(DashboardSnapshot.self, from: Data(SessionPreview.snapshotJSON.utf8)))
        let computer = try XCTUnwrap(model.connection("computer"))
        computer.updateSnapshot { $0.surfaces = [
            SurfaceState(name: "codex", connected: true, error: nil, health: "healthy", healthDetail: nil, capabilities: Capabilities())
        ] }
        let event = try JSONDecoder().decode(CatalogStreamEvent.self, from: Data(#"{"stream":"catalog","seq":7,"type":"surface.health","data":{"surface":"codex","health":"unavailable","detail":"discovery failed"}}"#.utf8))
        await computer.receiveCatalog([event])
        await computer.receiveCatalog([event])
        let surface = computer.snapshot?.surfaces.first { $0.name == "codex" }
        XCTAssertEqual(surface?.health, "unavailable")
        XCTAssertFalse(surface?.connected ?? true)
        XCTAssertEqual(surface?.healthDetail, "discovery failed")
    }

    @MainActor
    func testCatalogHealthEventCarriesRuntimeFixes() async throws {
        let model = Self.computerModel()
        model.setHostSnapshot(try JSONDecoder().decode(DashboardSnapshot.self, from: Data(SessionPreview.snapshotJSON.utf8)))
        let computer = try XCTUnwrap(model.connection("computer"))
        computer.updateSnapshot { $0.surfaces = [
            SurfaceState(name: "codex", connected: true, error: nil, health: "healthy", healthDetail: nil, capabilities: Capabilities())
        ] }
        let event = try JSONDecoder().decode(CatalogStreamEvent.self, from: Data(#"{"stream":"catalog","seq":8,"type":"surface.health","data":{"surface":"codex","health":"healthy","detail":"managed terminals unavailable","runtime":{"name":"Codex Desktop bridge","reachable":true,"durable":true,"notes":[{"problem":"standalone-missing","message":"managed terminals unavailable","remediation":"install the standalone Codex runtime: curl -fsSL https://chatgpt.com/codex/install.sh | sh"}]}}}"#.utf8))
        await computer.receiveCatalog([event])
        let surface = try XCTUnwrap(computer.snapshot?.surfaces.first { $0.name == "codex" })
        XCTAssertTrue(surface.needsAttention)
        XCTAssertEqual(surface.runtime?.advice.count, 1)
        XCTAssertTrue(surface.runtime?.advice.first?.contains("chatgpt.com/codex/install.sh") ?? false)
    }

    @MainActor
    func testCatalogQueueUpdatesCountAndPresenceComesFromTheDaemon() async throws {
        let model = Self.computerModel()
        model.setHostSnapshot(try JSONDecoder().decode(DashboardSnapshot.self, from: Data(SessionPreview.snapshotJSON.utf8)))
        let computer = try XCTUnwrap(model.connection("computer"))
        func upserted(_ seq: Int, queueCount: Int, current: Bool, reason: String?) throws -> CatalogStreamEvent {
            let currentReason = reason.map { #","currentReason":"\#($0)""# } ?? ""
            return try JSONDecoder().decode(CatalogStreamEvent.self, from: Data(#"{"stream":"catalog","seq":\#(seq),"type":"session.upserted","data":{"session":{"id":"queued-claude","surface":"claude","name":"Queued","status":"idle","queueCount":\#(queueCount),"open":false,"current":\#(current)\#(currentReason),"capabilities":{"send":true,"stream":true,"reply":true,"goal":false,"compact":false,"model":false,"interrupt":false,"steer":false}}}}"#.utf8))
        }
        await computer.receiveCatalog([try upserted(50, queueCount: 0, current: false, reason: nil)])
        let queued = try JSONDecoder().decode(CatalogStreamEvent.self, from: Data(#"{"stream":"catalog","seq":51,"type":"session.queue","data":{"sessionId":"queued-claude","queueCount":3}}"#.utf8))
        await computer.receiveCatalog([queued])
        var session = model.snapshot?.sessions.first { $0.id == "computer::queued-claude" }
        XCTAssertEqual(session?.queueCount, 3)
        XCTAssertEqual(session?.current, false)
        XCTAssertNil(session?.currentReason)
        await computer.receiveCatalog([try upserted(52, queueCount: 3, current: true, reason: "queued")])
        session = model.snapshot?.sessions.first { $0.id == "computer::queued-claude" }
        XCTAssertEqual(session?.current, true)
        XCTAssertEqual(session?.currentReason, "queued")
    }

    @MainActor
    func testCatalogRemovalDeletesOnlyItsSession() async throws {
        let model = Self.computerModel()
        model.setHostSnapshot(try JSONDecoder().decode(DashboardSnapshot.self, from: Data(SessionPreview.snapshotJSON.utf8)))
        let computer = try XCTUnwrap(model.connection("computer"))
        let before = model.snapshot!.sessions.count
        let event = try JSONDecoder().decode(CatalogStreamEvent.self, from: Data(#"{"stream":"catalog","seq":8,"type":"session.removed","data":{"sessionId":"demo"}}"#.utf8))
        await computer.receiveCatalog([event])
        XCTAssertNil(model.snapshot?.sessions.first { $0.id == "computer::demo" })
        XCTAssertEqual(model.snapshot?.totalSessions, before - 1)
    }

    func testEstimatedClaudeContextOverflowKeepsTokenCountEvidence() throws {
        let context = try JSONDecoder().decode(ContextState.self, from: Data(#"{"usedTokens":210,"contextWindow":200,"compacting":false,"compactionCount":0,"windowEstimated":true}"#.utf8))
        XCTAssertTrue(context.exceedsEstimatedWindow)

        let knownWindow = try JSONDecoder().decode(ContextState.self, from: Data(#"{"usedTokens":210,"contextWindow":200,"compacting":false,"compactionCount":0}"#.utf8))
        XCTAssertFalse(knownWindow.exceedsEstimatedWindow)
    }

    @MainActor
    func testSessionStreamRejectsEmptyItemIdentity() async throws {
        let model = Self.computerModel()
        var detail = try JSONDecoder().decode(SessionDetail.self, from: Data(SessionPreview.detailJSON.utf8))
        detail.session.id = "computer::demo"
        model.selectedSessionID = detail.session.id
        model.selectedDetail = detail
        let before = detail.timeline?.items
        let event = try JSONDecoder().decode(SessionStreamEvent.self, from: Data(#"{"stream":"session","sessionId":"demo","seq":1,"type":"item","data":{"itemId":"","version":1,"kind":"text","op":"upsert","ts":"2026-10-03T12:00:00Z","body":"must not replace existing rows","truncated":false}}"#.utf8))
        model.applySessionStreamEvent(event)
        XCTAssertEqual(model.selectedDetail?.timeline?.items, before)
    }

    @MainActor
    func testSessionStreamUpdatesARowInPlaceWhereverItIsShown() throws {
        let model = Self.computerModel()
        var detail = try JSONDecoder().decode(SessionDetail.self, from: Data(SessionPreview.detailJSON.utf8))
        detail.session.id = "computer::demo"
        let ids = try XCTUnwrap(detail.timeline?.items.map(\.id))
        model.selectedSessionID = detail.session.id
        model.selectedDetail = detail
        model.olderActivity = [TimelineItem(id: "early", kind: "message", role: "assistant", title: "assistant", text: "early", timestamp: nil, callId: nil, status: nil, truncated: false, truncationReason: nil, bodyRef: nil)]
        func update(_ id: String, _ body: String, seq: Int) throws {
            model.applySessionStreamEvent(try JSONDecoder().decode(SessionStreamEvent.self, from: Data(#"{"stream":"session","sessionId":"demo","seq":\#(seq),"type":"item","data":{"itemId":"\#(id)","version":2,"kind":"message","op":"upsert","role":"assistant","title":"assistant","ts":"2026-10-03T12:00:00Z","body":"\#(body)","truncated":false}}"#.utf8)))
        }

        try update(ids[0], "edited", seq: 1)
        XCTAssertEqual(model.selectedDetail?.timeline?.items.map(\.id), ids)
        XCTAssertEqual(model.selectedDetail?.timeline?.items.first?.text, "edited")

        try update("early", "edited early", seq: 2)
        XCTAssertEqual(model.selectedDetail?.timeline?.items.map(\.id), ids)
        XCTAssertEqual(model.olderActivity.map(\.text), ["edited early"])
    }

    func testSessionDateReadsEveryTimestampForm() {
        let whole = TimestampParser.date("2026-10-04T15:58:00Z")
        XCTAssertEqual(whole, Date(timeIntervalSince1970: 1_791_129_480))
        XCTAssertEqual(TimestampParser.date("2026-10-04T11:58:00-04:00"), whole)
        let fraction = TimestampParser.date("2026-10-04T15:58:00.25Z")
        XCTAssertEqual(fraction.map { $0.timeIntervalSince1970 }, 1_791_129_480.25)
        XCTAssertNotNil(TimestampParser.date("2026-10-04T15:58:00.123456789Z"))
        XCTAssertNil(TimestampParser.date("yesterday"))
        XCTAssertNil(TimestampParser.date("0001-01-01T00:00:00Z"))
    }

    @MainActor
    func testSessionStreamKeepsPeerMessageSender() throws {
        let model = Self.computerModel()
        var detail = try JSONDecoder().decode(SessionDetail.self, from: Data(SessionPreview.detailJSON.utf8))
        detail.session.id = "computer::demo"
        detail.timeline = SessionTimeline(nextBefore: nil, items: [], source: "fixture", truncated: false, unavailableReason: nil)
        model.selectedSessionID = detail.session.id
        model.selectedDetail = detail
        let event = try JSONDecoder().decode(SessionStreamEvent.self, from: Data(#"{"stream":"session","sessionId":"demo","seq":1,"type":"item","data":{"itemId":"m1","version":1,"kind":"message","op":"append","role":"user","title":"user","ts":"2026-10-03T12:00:00Z","body":"[from builder] Branch is ready","truncated":false},"item":{"id":"m1","kind":"message","role":"peer","origin":"peer","sender":"builder","title":"builder","text":"Branch is ready","timestamp":"2026-10-03T12:00:00Z","truncated":false,"agent":{"direction":"in","kind":"peer","peer":"builder","summary":"Branch is ready"}}}"#.utf8))
        model.applySessionStreamEvent(event)
        let item = try XCTUnwrap(model.selectedDetail?.timeline?.items.first)
        XCTAssertEqual(item.role, "peer")
        XCTAssertEqual(item.text, "Branch is ready")
        XCTAssertEqual(item.agent, AgentMessage(direction: "in", kind: "peer", peer: "builder", summary: "Branch is ready"))
    }

    func testAgentMessagesFoldUnlessTheyEndTheTranscript() throws {
        func peer(_ id: String, _ sender: String) -> TimelineItem {
            var item = TimelineItem(id: id, kind: "message", role: "peer", title: sender, text: "hi", timestamp: nil, callId: nil, status: nil, truncated: false, truncationReason: nil, bodyRef: nil)
            item.agent = AgentMessage(direction: "in", kind: "peer", peer: sender, summary: "hi")
            return item
        }
        let reply = TimelineItem(id: "r", kind: "message", role: "assistant", title: "assistant", text: "ok", timestamp: nil, callId: nil, status: nil, truncated: false, truncationReason: nil, bodyRef: nil)
        let done = TimelineItem(id: "d", kind: "done", role: nil, title: "done", text: "", timestamp: nil, callId: nil, status: nil, truncated: false, truncationReason: nil, bodyRef: nil)
        let groups = TimelineGroup.make([peer("a", "@x"), done, peer("b", "@y"), reply])
        XCTAssertEqual(groups.map(\.id), [TranscriptRowID.fold(TranscriptRowID.group("a")), TranscriptRowID.group("r")])
        XCTAssertEqual(groups.first?.foldLabel, "2 messages from agents")
        XCTAssertEqual(TimelineGroup.make([reply, peer("a", "@x"), peer("b", "@y")]).map(\.id), ["r", "a", "b"].map(TranscriptRowID.group))
        XCTAssertEqual(TimelineGroup.make([peer("a", "@x"), peer("b", "@y"), reply], foldAgents: false).map(\.id), ["a", "b", "r"].map(TranscriptRowID.group))
    }

    func testNoticesSharingALineButNotTheirTextStaySeparate() throws {
        func notice(_ id: String, _ text: String) -> TimelineItem {
            var item = TimelineItem(id: id, kind: "event", role: "system", title: "Agenthail", text: text, timestamp: nil, callId: nil, status: nil, truncated: false, truncationReason: nil, bodyRef: nil)
            item.agent = AgentMessage(direction: "in", kind: "notice", peer: "Agenthail", summary: "@w is waiting on you")
            item.shown = "@w is waiting on you"
            return item
        }
        let groups = TimelineGroup.make([notice("a", "@w is waiting on you\nid q1"), notice("b", "@w is waiting on you\nid q2")], foldAgents: false)
        XCTAssertEqual(groups.flatMap { $0.items.map(\.id) }, ["a", "b"])
    }

    func testRepeatedNoticesShareOneRowAndAgentRunsSitTight() throws {
        func notice(_ id: String, _ text: String) -> TimelineItem {
            var item = TimelineItem(id: id, kind: "event", role: "system", title: "Usage limit reset", text: text, timestamp: nil, callId: nil, status: nil, truncated: false, truncationReason: nil, bodyRef: nil)
            item.agent = AgentMessage(direction: "in", kind: "notice", peer: "Usage limit reset", summary: text)
            return item
        }
        func peer(_ id: String) -> TimelineItem {
            var item = TimelineItem(id: id, kind: "message", role: "peer", title: "@x", text: "hi", timestamp: nil, callId: nil, status: nil, truncated: false, truncationReason: nil, bodyRef: nil)
            item.agent = AgentMessage(direction: "in", kind: "peer", peer: "@x", summary: "hi")
            return item
        }
        let reply = TimelineItem(id: "r", kind: "message", role: "assistant", title: "assistant", text: "ok", timestamp: nil, callId: nil, status: nil, truncated: false, truncationReason: nil, bodyRef: nil)
        let resume = "Your usage limit has reset. Continue the work that was interrupted."
        let groups = TimelineGroup.make([reply] + (1...6).map { notice("n\($0)", resume) })
        XCTAssertEqual(groups.map(\.id), ["r", "n1"].map(TranscriptRowID.group))
        XCTAssertEqual(groups.last?.repeats, 6)
        XCTAssertEqual(groups.last?.items.map(\.id), ["n6"])
        XCTAssertEqual(AgentMessage.chip("Usage limit reset", repeats: 6), "Usage limit reset ×6")
        let run = TimelineGroup.make([reply, peer("a"), peer("b"), notice("c", resume)])
        XCTAssertEqual(run.map(\.tightAbove), [false, false, true, true])
        let folded = TimelineGroup.make([notice("x", resume), notice("y", resume), peer("p"), reply])
        XCTAssertEqual(folded.first?.foldLabel, "3 updates · 2 Agenthail notices, 1 agent message")
        XCTAssertEqual(folded.first?.repeatsByItem["y"], 2)
        XCTAssertEqual(folded.first?.items.map(\.id), ["y", "p"])
        XCTAssertEqual(AgentRowStyle.previewLines, 1)
    }

    func testConsecutiveSendsShareOneGroupWithTheirResults() throws {
        func send(_ id: String) -> TimelineItem {
            var item = TimelineItem(id: id, kind: "toolCall", role: "assistant", title: "Bash", text: "", timestamp: nil, callId: "c" + id, status: nil, truncated: false, truncationReason: nil, bodyRef: nil)
            item.agent = AgentMessage(direction: "out", kind: "send", peer: "x", summary: "go")
            return item
        }
        func result(_ id: String) -> TimelineItem {
            TimelineItem(id: "r" + id, kind: "toolResult", role: nil, title: "Bash", text: "ok", timestamp: nil, callId: "c" + id, status: nil, truncated: false, truncationReason: nil, bodyRef: nil)
        }
        let reply = TimelineItem(id: "m", kind: "message", role: "assistant", title: "assistant", text: "ok", timestamp: nil, callId: nil, status: nil, truncated: false, truncationReason: nil, bodyRef: nil)
        let groups = TimelineGroup.make([send("a"), send("b"), result("a"), result("b"), reply, send("c")])
        XCTAssertEqual(groups.map(\.id), ["a", "m", "c"].map(TranscriptRowID.group))
        XCTAssertEqual(groups[0].items.map(\.id), ["a", "b", "ra", "rb"])
        XCTAssertTrue(groups[0].isSend)
    }

    @MainActor
    func testSessionStreamPreservesJournalItemMetadataAndBodyReference() throws {
        let model = Self.computerModel()
        var detail = try JSONDecoder().decode(SessionDetail.self, from: Data(SessionPreview.detailJSON.utf8))
        detail.session.id = "computer::demo"
        detail.timeline = SessionTimeline(nextBefore: nil, items: [], source: "fixture", truncated: false, unavailableReason: nil)
        model.selectedSessionID = detail.session.id
        model.selectedDetail = detail
        let event = try JSONDecoder().decode(SessionStreamEvent.self, from: Data(#"{"stream":"session","sessionId":"demo","seq":1,"type":"item","data":{"itemId":"message-1","version":1,"kind":"message","op":"append","role":"user","title":"user","status":"complete","turnId":"turn-1","callId":"call-1","truncationReason":"body_budget","ts":"2026-10-03T12:00:00Z","body":"journal body","truncated":true,"bodyRef":"body-ref-1","attachment":{"id":"image-1","mediaType":"image/png","width":320,"height":200,"bytes":4096}}}"#.utf8))
        model.applySessionStreamEvent(event)
        let item = try XCTUnwrap(model.selectedDetail?.timeline?.items.first)
        XCTAssertEqual(item.role, "user")
        XCTAssertEqual(item.title, "user")
        XCTAssertEqual(item.status, "complete")
        XCTAssertEqual(item.callId, "call-1")
        XCTAssertEqual(item.truncationReason, "body_budget")
        XCTAssertEqual(item.bodyRef, "body-ref-1")
        XCTAssertEqual(item.attachment?.id, "image-1")
    }

    @MainActor
    func testRetainedBodyLoadsAllBoundedRanges() async throws {
        RetainedBodyURLProtocol.state.reset(total: 40_000)
        let configuration = FixtureScope.open(self).configuration([RetainedBodyURLProtocol.self])
        let model = AgenthailIOSModel(api: AgenthailAPI(baseURL: URL(string: "https://fixture.invalid")!, token: "fixture", session: URLSession(configuration: configuration)))
        model.selectedSessionID = "computer::demo"
        let item = TimelineItem(id: "body", kind: "toolResult", role: nil, title: "Result", text: "prefix", timestamp: nil, callId: nil, status: nil, truncated: true, truncationReason: nil, bodyRef: "body-ref", attachment: nil)

        let result = await model.retainedSessionBody(for: item)

        XCTAssertEqual(result?.text.count, 40_000)
        XCTAssertNil(result?.error)
        XCTAssertGreaterThan(RetainedBodyURLProtocol.state.requestCount, 1)
    }

    @MainActor
    func testRetainedBodyRestartsOnceWhenTheBodyIsRewrittenBetweenRanges() async throws {
        RetainedBodyURLProtocol.state.reset(total: 40_000, rewriteBeforeRequest: [2])
        let configuration = FixtureScope.open(self).configuration([RetainedBodyURLProtocol.self])
        let model = AgenthailIOSModel(api: AgenthailAPI(baseURL: URL(string: "https://fixture.invalid")!, token: "fixture", session: URLSession(configuration: configuration)))
        model.selectedSessionID = "computer::demo"
        let item = TimelineItem(id: "body", kind: "toolResult", role: nil, title: "Result", text: "prefix", timestamp: nil, callId: nil, status: nil, truncated: true, truncationReason: nil, bodyRef: "body-ref", attachment: nil)

        let result = await model.retainedSessionBody(for: item)

        XCTAssertNil(result?.error)
        XCTAssertEqual(result?.text, String(repeating: "y", count: 40_000))
        let sent = RetainedBodyURLProtocol.state.versionsSent
        XCTAssertEqual(sent.first, .some(nil))
        XCTAssertEqual(sent[1], "1")
        XCTAssertTrue(sent.dropFirst(2).allSatisfy { $0 == "2" })
    }

    @MainActor
    func testRetainedBodyFromAHostWithoutBodyVersionsLoadsUnpinned() async throws {
        RetainedBodyURLProtocol.state.reset(total: 40_000, unversioned: true)
        let configuration = FixtureScope.open(self).configuration([RetainedBodyURLProtocol.self])
        let model = AgenthailIOSModel(api: AgenthailAPI(baseURL: URL(string: "https://fixture.invalid")!, token: "fixture", session: URLSession(configuration: configuration)))
        model.selectedSessionID = "computer::demo"
        let item = TimelineItem(id: "body", kind: "toolResult", role: nil, title: "Result", text: "prefix", timestamp: nil, callId: nil, status: nil, truncated: true, truncationReason: nil, bodyRef: "body-ref", attachment: nil)

        let result = await model.retainedSessionBody(for: item)

        XCTAssertNil(result?.error)
        XCTAssertEqual(result?.text.count, 40_000)
        let sent = RetainedBodyURLProtocol.state.versionsSent
        XCTAssertGreaterThan(sent.count, 1)
        XCTAssertTrue(sent.allSatisfy { $0 == nil })
    }

    @MainActor
    func testRetainedBodyReportsASecondRewriteInsteadOfJoiningBodies() async throws {
        RetainedBodyURLProtocol.state.reset(total: 40_000, rewriteBeforeRequest: [2, 4])
        let configuration = FixtureScope.open(self).configuration([RetainedBodyURLProtocol.self])
        let model = AgenthailIOSModel(api: AgenthailAPI(baseURL: URL(string: "https://fixture.invalid")!, token: "fixture", session: URLSession(configuration: configuration)))
        model.selectedSessionID = "computer::demo"
        let item = TimelineItem(id: "body", kind: "toolResult", role: nil, title: "Result", text: "prefix", timestamp: nil, callId: nil, status: nil, truncated: true, truncationReason: nil, bodyRef: "body-ref", attachment: nil)

        let result = await model.retainedSessionBody(for: item)

        XCTAssertEqual(result?.error, "The body was rewritten since that version; read it again from the start.")
        XCTAssertFalse(result?.text.contains("x") ?? true)
    }

    func testSessionAttachmentFetchIsAuthenticatedAndBounded() async throws {
        AttachmentURLProtocol.state.reset(oversized: false)
        let configuration = FixtureScope.open(self).configuration([AttachmentURLProtocol.self])
        let api = AgenthailAPI(baseURL: URL(string: "https://fixture.invalid")!, token: "secret", session: URLSession(configuration: configuration))
        let data = try await api.sessionAttachment(sessionID: "demo", id: "image-1")
        XCTAssertEqual(data, Data([137, 80, 78, 71]))
        XCTAssertEqual(AttachmentURLProtocol.state.authorization, "Bearer secret")
        XCTAssertEqual(AttachmentURLProtocol.state.sessionID, "demo")
        XCTAssertEqual(AttachmentURLProtocol.state.attachmentID, "image-1")

        AttachmentURLProtocol.state.reset(oversized: true)
        do {
            _ = try await api.sessionAttachment(sessionID: "demo", id: "large")
            XCTFail("Expected oversized attachment to be rejected")
        } catch let error as AgenthailAPIError {
            XCTAssertEqual(error.errorDescription, "This image is too large to display on the device.")
        }
    }

    @MainActor
    func testRetainedBodyReportsEightMiBCapInsteadOfPretendingPrefixIsFull() async throws {
        RetainedBodyURLProtocol.state.reset(total: (8 << 20) + 1)
        let configuration = FixtureScope.open(self).configuration([RetainedBodyURLProtocol.self])
        let model = AgenthailIOSModel(api: AgenthailAPI(baseURL: URL(string: "https://fixture.invalid")!, token: "fixture", session: URLSession(configuration: configuration)))
        model.selectedSessionID = "computer::demo"
        let item = TimelineItem(id: "body", kind: "toolResult", role: nil, title: "Result", text: "prefix", timestamp: nil, callId: nil, status: nil, truncated: true, truncationReason: nil, bodyRef: "body-ref", attachment: nil)

        let result = await model.retainedSessionBody(for: item)

        XCTAssertEqual(result?.text.count, 8 << 20)
        XCTAssertEqual(result?.error, "The retained body exceeds the 8 MiB display limit.")
    }

    @MainActor
    func testRetainedBodyRejectsInvalidUTF8RangeBoundary() async throws {
        RetainedBodyURLProtocol.state.reset(total: 40_000, invalidBoundary: true)
        let configuration = FixtureScope.open(self).configuration([RetainedBodyURLProtocol.self])
        let model = AgenthailIOSModel(api: AgenthailAPI(baseURL: URL(string: "https://fixture.invalid")!, token: "fixture", session: URLSession(configuration: configuration)))
        model.selectedSessionID = "computer::demo"
        let item = TimelineItem(id: "body", kind: "toolResult", role: nil, title: "Result", text: "prefix", timestamp: nil, callId: nil, status: nil, truncated: true, truncationReason: nil, bodyRef: "body-ref", attachment: nil)

        let result = await model.retainedSessionBody(for: item)

        XCTAssertEqual(result?.error, "The retained body is not valid UTF-8 at a range boundary.")
    }

    @MainActor
    func testSessionStreamUpdatesAndClearsContextAndGoalImmediately() throws {
        let model = Self.computerModel()
        var detail = try JSONDecoder().decode(SessionDetail.self, from: Data(SessionPreview.detailJSON.utf8))
        detail.session.id = "computer::demo"
        detail.timeline = SessionTimeline(nextBefore: nil, items: [], source: "fixture", truncated: false, unavailableReason: nil)
        model.selectedSessionID = detail.session.id
        model.selectedDetail = detail

        let contextEvent = try JSONDecoder().decode(SessionStreamEvent.self, from: Data(#"{"stream":"session","sessionId":"demo","seq":2,"type":"item","data":{"itemId":"","version":1,"kind":"context","op":"upsert","ts":"2026-10-03T12:00:01Z","context":{"usedTokens":12,"contextWindow":100,"compacting":false,"compactionCount":0},"truncated":false}}"#.utf8))
        model.applySessionStreamEvent(contextEvent)
        XCTAssertEqual(model.selectedDetail?.context?.usedTokens, 12)

        let goalEvent = try JSONDecoder().decode(SessionStreamEvent.self, from: Data(#"{"stream":"session","sessionId":"demo","seq":3,"type":"item","data":{"itemId":"","version":1,"kind":"goal","op":"upsert","ts":"2026-10-03T12:00:02Z","goal":{"objective":"Ship the fix","status":"active"},"truncated":false}}"#.utf8))
        model.applySessionStreamEvent(goalEvent)
        XCTAssertEqual(model.selectedDetail?.goal?.objective, "Ship the fix")

        let clearEvent = try JSONDecoder().decode(SessionStreamEvent.self, from: Data(#"{"stream":"session","sessionId":"demo","seq":4,"type":"item","data":{"itemId":"","version":2,"kind":"goal","op":"upsert","ts":"2026-10-03T12:00:03Z","goal":null,"truncated":false}}"#.utf8))
        model.applySessionStreamEvent(clearEvent)
        XCTAssertNil(model.selectedDetail?.goal)
    }

    @MainActor
    func testSessionStreamStateEventsNeverBecomeTimelineRows() throws {
        let model = Self.computerModel()
        var detail = try JSONDecoder().decode(SessionDetail.self, from: Data(SessionPreview.detailJSON.utf8))
        detail.session.id = "computer::demo"
        detail.timeline = SessionTimeline(nextBefore: nil, items: [], source: "fixture", truncated: false, unavailableReason: nil)
        model.selectedSessionID = detail.session.id
        model.selectedDetail = detail

        let goalEvent = try JSONDecoder().decode(SessionStreamEvent.self, from: Data(#"{"stream":"session","sessionId":"demo","seq":2,"type":"item","data":{"itemId":"state:goal","version":1,"kind":"goal","op":"replace","ts":"2026-10-23T02:30:00Z","goal":{"objective":"An objective finished days ago","status":"complete"},"truncated":false}}"#.utf8))
        model.applySessionStreamEvent(goalEvent)
        let contextEvent = try JSONDecoder().decode(SessionStreamEvent.self, from: Data(#"{"stream":"session","sessionId":"demo","seq":3,"type":"item","data":{"itemId":"state:context","version":1,"kind":"context","op":"replace","ts":"2026-10-23T02:30:01Z","context":{"usedTokens":12,"contextWindow":100,"compacting":false,"compactionCount":0},"truncated":false}}"#.utf8))
        model.applySessionStreamEvent(contextEvent)

        XCTAssertEqual(model.selectedDetail?.goal?.status, "complete")
        XCTAssertEqual(model.selectedDetail?.context?.usedTokens, 12)
        XCTAssertEqual(model.selectedDetail?.timeline?.items, [])
    }

    @MainActor
    func testSessionStreamSourceResetShowsTheBoundedReasonWithoutAddingTimelineActivity() async throws {
        let model = Self.computerModel()
        var detail = try JSONDecoder().decode(SessionDetail.self, from: Data(SessionPreview.detailJSON.utf8))
        detail.session.id = "computer::demo"
        model.selectedSessionID = detail.session.id
        model.selectedDetail = detail
        let before = detail.timeline?.items
        let event = try JSONDecoder().decode(SessionStreamEvent.self, from: Data(#"{"stream":"session","sessionId":"demo","seq":2,"type":"item","data":{"itemId":"source","version":1,"kind":"source-error","op":"reset","ts":"2026-10-03T12:00:00Z","reason":"upstream unavailable","truncated":false}}"#.utf8))
        model.applySessionStreamEvent(event)
        XCTAssertEqual(model.sessionError, "upstream unavailable")
        XCTAssertEqual(model.selectedDetail?.timeline?.items, before)
    }

    @MainActor
    func testEventRefreshDoesNotRestorePreviousSelection() async {
        let probe = IOSSelectionProbe()
        probe.selectedID = "A"
        async let stale: Void = probe.refresh("A", delay: .milliseconds(120))
        probe.selectedID = "B"
        async let current: Void = probe.refresh("B", delay: .milliseconds(10))
        _ = await (stale, current)
        XCTAssertEqual(probe.selectedID, "B")
        XCTAssertEqual(probe.detailID, "B")
    }

    @MainActor
    func testEventStreamOnlyReportsConfirmedOutage() throws {
        let model = Self.computerModel()
        let computer = try XCTUnwrap(model.connection("computer"))
        computer.recordStreamInterruption(probeError: nil)
        XCTAssertTrue(model.reconnecting)
        XCTAssertNil(model.connectionError)
        computer.recordStreamInterruption(probeError: NSError(domain: "network", code: -1, userInfo: [NSLocalizedDescriptionKey: "offline"]))
        XCTAssertFalse(model.reconnecting)
        XCTAssertEqual(model.connectionError, "offline")
    }

    @MainActor
    func testForegroundConnectionRetriesAfterTransientOutage() async throws {
        KeychainStore.removeAll()
        try Self.pair("hmac", "https://mac.tailnet.ts.net")
        FlakyConnectionURLProtocol.state.reset()
        let configuration = FixtureScope.open(self).configuration([FlakyConnectionURLProtocol.self])
        let model = AgenthailIOSModel(autoConnect: false, session: URLSession(configuration: configuration))
        model.resumeConnection()
        for _ in 0..<150 where !FlakyConnectionURLProtocol.state.connected {
            try await Task.sleep(for: .milliseconds(20))
        }
        for _ in 0..<150 where model.reconnecting {
            try await Task.sleep(for: .milliseconds(20))
        }
        XCTAssertGreaterThanOrEqual(FlakyConnectionURLProtocol.state.versionRequests, 2)
        XCTAssertTrue(FlakyConnectionURLProtocol.state.connected)
        XCTAssertNotNil(model.snapshot)
        XCTAssertFalse(model.reconnecting)
        XCTAssertEqual(model.hosts.first?.reconnecting, false)
        model.forgetHost("hmac")
        KeychainStore.removeAll()
    }

    @MainActor
    func testIncompatibleProtocolDoesNotRetry() async throws {
        KeychainStore.removeAll()
        try Self.pair("hmac", "https://mac.tailnet.ts.net")
        IncompatibleConnectionURLProtocol.requests.reset()
        let configuration = FixtureScope.open(self).configuration([IncompatibleConnectionURLProtocol.self])
        let model = AgenthailIOSModel(autoConnect: false, session: URLSession(configuration: configuration))
        model.connect()
        try await Task.sleep(for: .milliseconds(1200))
        XCTAssertEqual(IncompatibleConnectionURLProtocol.requests.snapshot().count, 1)
        XCTAssertFalse(model.reconnecting)
        model.forgetHost("hmac")
        KeychainStore.removeAll()
    }

    @MainActor
    func testAComputerOnAnOlderAgenthailAsksToBeUpdatedAndDoesNotRetry() async throws {
        KeychainStore.removeAll()
        try Self.pair("hold", "https://old.tailnet.ts.net")
        IncompatibleConnectionURLProtocol.requests.reset()
        IncompatibleConnectionURLProtocol.version = #"{"protocol":1,"minimumProtocol":1,"maximumProtocol":1}"#
        defer { IncompatibleConnectionURLProtocol.version = #"{"protocol":3,"minimumProtocol":3,"maximumProtocol":3}"# }
        let configuration = FixtureScope.open(self).configuration([IncompatibleConnectionURLProtocol.self])
        let model = AgenthailIOSModel(autoConnect: false, session: URLSession(configuration: configuration))
        model.connect()
        try await Task.sleep(for: .milliseconds(1200))
        XCTAssertEqual(IncompatibleConnectionURLProtocol.requests.snapshot().count, 1, "an older computer was asked for a snapshot it cannot serve")
        XCTAssertFalse(model.reconnecting)
        let connection = try XCTUnwrap(model.connection("hold"))
        XCTAssertEqual(connection.connectionError, "Update Agenthail on \(connection.name) to connect.")
        model.forgetHost("hold")
        KeychainStore.removeAll()
    }

    func testPairingLinksRequireSecureTailscaleEndpoint() throws {
        XCTAssertThrowsError(try PairingLink(url: URL(string: "agenthail://pair?endpoint=http%3A%2F%2Fmac.tailnet.ts.net%3A7412&secret=12345678901234567890")!))
        XCTAssertThrowsError(try PairingLink(url: URL(string: "agenthail://pair?endpoint=https%3A%2F%2Fattacker.example&secret=12345678901234567890")!))
        XCTAssertThrowsError(try PairingLink(url: URL(string: "agenthail://pair?endpoint=https%3A%2F%2Fmac.tailnet.ts.net%3A7412&secret=12345678901234567890")!))
        let valid = try PairingLink(url: Self.pairingLink("mac", host: "hmac", name: "studio"))
        XCTAssertEqual(valid.endpoint.host, "mac.tailnet.ts.net")
        XCTAssertEqual(valid.hostID, "hmac")
        XCTAssertEqual(valid.hostName, "studio")
    }

    @MainActor
    func testAPairingLinkAddsANewComputerAndReconnectsAKnownOne() throws {
        KeychainStore.removeAll()
        try Self.pair("hold", "https://old.tailnet.ts.net:7412", name: "old")
        let model = AgenthailIOSModel(autoConnect: false)
        model.handlePairingURL(Self.pairingLink("new", host: "hnew"))
        XCTAssertTrue(model.isPaired)
        XCTAssertTrue(model.showPairingConfirmation)
        XCTAssertEqual(model.pairingConfirmationTitle, "Add new?")
        XCTAssertEqual(model.pairingConfirmationAction, "Add computer")
        XCTAssertTrue(model.pairingConfirmationMessage.contains("new.tailnet.ts.net"))
        model.cancelPairing()
        model.handlePairingURL(Self.pairingLink("moved", host: "hold", name: "old"))
        XCTAssertEqual(model.pairingConfirmationTitle, "Reconnect old?", "a known computer at a new address is the same computer")
        XCTAssertEqual(model.pairingConfirmationAction, "Reconnect")
        model.cancelPairing()
        model.handlePairingURL(Self.pairingLink("old", host: "hfresh", name: "fresh"))
        XCTAssertEqual(model.pairingConfirmationTitle, "Add fresh?", "a new computer at a known address is a new computer")
        XCTAssertEqual(model.pairingConfirmationAction, "Add computer")
        KeychainStore.removeAll()
    }

    @MainActor
    func testPairingAnotherComputerKeepsTheFirst() async throws {
        KeychainStore.removeAll()
        try Self.pair("hold", "https://old.tailnet.ts.net:7412", name: "old")
        ReplacementURLProtocol.recorder.reset()
        let configuration = FixtureScope.open(self).configuration([ReplacementURLProtocol.self])
        let model = AgenthailIOSModel(autoConnect: false, session: URLSession(configuration: configuration))
        model.handlePairingURL(Self.pairingLink("new", host: "hnew"))
        model.confirmPairing()
        for _ in 0..<100 where model.hosts.count < 2 { try await Task.sleep(for: .milliseconds(20)) }
        XCTAssertEqual(model.hosts.map(\.id), ["hold", "hnew"])
        XCTAssertEqual(PairedCredential.all().map(\.hostID), ["hold", "hnew"])
        XCTAssertEqual(PairedCredential.all().last?.token, "new-token")
        XCTAssertFalse(ReplacementURLProtocol.recorder.snapshot().contains { $0.hasPrefix("DELETE old.tailnet.ts.net") })
        KeychainStore.removeAll()
    }

    @MainActor
    func testACodeThatAnswersForAnotherComputerIsRefusedAndRevoked() async throws {
        KeychainStore.removeAll()
        try Self.pair("hother", "https://other.tailnet.ts.net", name: "other", token: "other-token")
        ReplacementURLProtocol.recorder.reset()
        let configuration = FixtureScope.open(self).configuration([ReplacementURLProtocol.self])
        let model = AgenthailIOSModel(autoConnect: false, session: URLSession(configuration: configuration))
        model.handlePairingURL(Self.pairingLink("new", host: "hother", name: "other"))
        XCTAssertEqual(model.pairingConfirmationTitle, "Reconnect other?")
        model.confirmPairing()
        for _ in 0..<100 where model.operationError == nil { try await Task.sleep(for: .milliseconds(20)) }
        XCTAssertNotNil(model.operationError)
        XCTAssertEqual(PairedCredential.all().map(\.hostID), ["hother"])
        XCTAssertEqual(PairedCredential.all().first?.token, "other-token")
        XCTAssertTrue(ReplacementURLProtocol.recorder.snapshot().contains("DELETE new.tailnet.ts.net/api/v1/device"))
        XCTAssertFalse(ReplacementURLProtocol.recorder.snapshot().contains { $0.contains("other.tailnet.ts.net") })
        KeychainStore.removeAll()
    }

    @MainActor
    func testReconnectingAComputerReplacesOnlyItsEntryAndRevokesItsOldTokenAndPush() async throws {
        KeychainStore.removeAll()
        try Self.pair("hnew", "https://new.tailnet.ts.net:7412", name: "new", token: "old-token")
        try Self.pair("hother", "https://other.tailnet.ts.net", name: "other", token: "other-token")
        try KeychainStore.set("https://relay.example", account: HostConnection.relayAccount("hnew"))
        let stored = #"{"registration":{"installationId":"old-installation","credential":"old-credential","expiresAt":9223372036854775807},"deviceToken":"device","environment":"sandbox","endpoint":"https://new.tailnet.ts.net:7412"}"#
        try KeychainStore.set(stored, account: "push:hnew")
        ReplacementURLProtocol.recorder.reset()
        let configuration = FixtureScope.open(self).configuration([ReplacementURLProtocol.self])
        let model = AgenthailIOSModel(autoConnect: false, session: URLSession(configuration: configuration))
        model.handlePairingURL(Self.pairingLink("new", host: "hnew"))
        XCTAssertEqual(model.pairingConfirmationTitle, "Reconnect new?")
        model.confirmPairing()
        for _ in 0..<100 where KeychainStore.get("push:hnew") != nil { try await Task.sleep(for: .milliseconds(20)) }
        for _ in 0..<100 where PairedCredential.all().first(where: { $0.hostID == "hnew" })?.token != "new-token" { try await Task.sleep(for: .milliseconds(20)) }
        XCTAssertEqual(PairedCredential.all().map(\.hostID), ["hnew", "hother"], "the reconnected computer keeps its place")
        XCTAssertEqual(PairedCredential.all().first { $0.hostID == "hother" }?.token, "other-token")
        XCTAssertNil(KeychainStore.get("push:hnew"))
        let requests = ReplacementURLProtocol.recorder.snapshot()
        XCTAssertTrue(requests.contains("DELETE relay.example/v1/register"))
        XCTAssertTrue(requests.contains("DELETE new.tailnet.ts.net/api/v1/device/push"))
        XCTAssertTrue(requests.contains("DELETE new.tailnet.ts.net/api/v1/device"))
        XCTAssertFalse(requests.contains { $0.contains("other.tailnet.ts.net") })
        XCTAssertEqual(model.hosts.map(\.id), ["hnew", "hother"])
        KeychainStore.removeAll()
    }

    @MainActor
    func testTheOldSingleComputerPairingIsRevokedThenDeleted() async throws {
        KeychainStore.removeAll()
        try KeychainStore.set("https://old.tailnet.ts.net:7412", account: "endpoint")
        try KeychainStore.set("old-token", account: "token")
        try KeychainStore.set("https://relay.example", account: "pushRelayURL")
        let registration = PushRegistration(installationId: "old-installation", credential: "old-credential", expiresAt: Int64.max)
        try KeychainStore.set(try JSONEncoder().encode(registration).base64EncodedString(), account: "pushRegistration")
        ReplacementURLProtocol.recorder.reset()
        let configuration = FixtureScope.open(self).configuration([ReplacementURLProtocol.self])
        let model = AgenthailIOSModel(autoConnect: false, session: URLSession(configuration: configuration))
        for _ in 0..<100 where KeychainStore.get("token") != nil { try await Task.sleep(for: .milliseconds(20)) }
        XCTAssertFalse(model.isPaired)
        XCTAssertNil(KeychainStore.get("endpoint"))
        XCTAssertNil(KeychainStore.get("pushRegistration"))
        let requests = ReplacementURLProtocol.recorder.snapshot()
        XCTAssertTrue(requests.contains("DELETE relay.example/v1/register"))
        XCTAssertTrue(requests.contains("DELETE old.tailnet.ts.net/api/v1/device"))
        KeychainStore.removeAll()
    }

    func testPushRegistrationRenewsBeforeExpiry() {
        let now = Date().timeIntervalSince1970 * 1000
        XCTAssertTrue(PushRegistration(installationId: "old", credential: "secret", expiresAt: Int64(now + 6 * 24 * 60 * 60 * 1000)).needsRenewal)
        XCTAssertFalse(PushRegistration(installationId: "fresh", credential: "secret", expiresAt: Int64(now + 8 * 24 * 60 * 60 * 1000)).needsRenewal)
        XCTAssertTrue(PushRegistration(installationId: "legacy", credential: "secret", expiresAt: nil).needsRenewal)
    }

    func testPushRelayChecksStoredCredential() async throws {
        ReplacementURLProtocol.recorder.reset()
        let configuration = FixtureScope.open(self).configuration([ReplacementURLProtocol.self])
        let relay = PushRelayClient(baseURL: URL(string: "https://relay.example")!, session: URLSession(configuration: configuration))
        try await relay.validate(PushRegistration(installationId: "installation", credential: "credential", expiresAt: Int64.max))
        XCTAssertTrue(ReplacementURLProtocol.recorder.snapshot().contains("POST relay.example/v1/register/check"))
    }

    @MainActor
    func testForgettingAComputerWhileOfflineKeepsTheOthers() throws {
        KeychainStore.removeAll()
        try Self.pair("hgone", "https://gone.tailnet.ts.net")
        try Self.pair("hkept", "https://kept.tailnet.ts.net")
        try KeychainStore.set("registration", account: "push:hgone")
        try KeychainStore.set("registration", account: "push:hkept")
        let model = AgenthailIOSModel(autoConnect: false)
        model.forgetHost("hgone")
        XCTAssertNil(KeychainStore.get(PairedCredential.account(for: "hgone")))
        XCTAssertNil(KeychainStore.get("push:hgone"))
        XCTAssertNotNil(KeychainStore.get(PairedCredential.account(for: "hkept")))
        XCTAssertNotNil(KeychainStore.get("push:hkept"))
        XCTAssertEqual(model.hosts.map(\.id), ["hkept"])
        XCTAssertTrue(model.isPaired)
        model.forgetHost("hkept")
        XCTAssertFalse(model.isPaired)
        KeychainStore.removeAll()
    }

    @MainActor
    static func computerModel() -> AgenthailIOSModel {
        AgenthailIOSModel(api: AgenthailAPI(baseURL: URL(string: "https://fixture.invalid")!, token: "fixture"))
    }

    static func pairingLink(_ label: String, host: String, name: String? = nil) -> URL {
        var components = URLComponents(string: "agenthail://pair")!
        components.queryItems = [URLQueryItem(name: "endpoint", value: "https://\(label).tailnet.ts.net:7412"), URLQueryItem(name: "secret", value: "12345678901234567890"), URLQueryItem(name: "host", value: host)]
        if let name { components.queryItems?.append(URLQueryItem(name: "name", value: name)) }
        return components.url!
    }

    static func pair(_ hostID: String, _ endpoint: String, name: String? = nil, token: String = "token") throws {
        try PairedCredential.save(PairedHostCredential(hostID: hostID, hostName: name ?? hostID, endpoint: URL(string: endpoint)!, token: token, pairedAt: Date()))
    }
}

private final class RetainedBodyState: @unchecked Sendable {
    private let lock = NSLock()
    private var total = 0
    private var invalidBoundary = false
    private var requests = 0
    private var version: UInt64 = 1
    private var rewriteBeforeRequest: Set<Int> = []
    private var unversioned = false
    private var sentVersions: [String?] = []
    var requestCount: Int { lock.withLock { requests } }
    var versionsSent: [String?] { lock.withLock { sentVersions } }
    func reset(total: Int, invalidBoundary: Bool = false, rewriteBeforeRequest: Set<Int> = [], unversioned: Bool = false) {
        lock.withLock { self.total = total; self.invalidBoundary = invalidBoundary; self.rewriteBeforeRequest = rewriteBeforeRequest; self.unversioned = unversioned; requests = 0; version = 1; sentVersions = [] }
    }
    func response(start: Int, end: Int, expected: String?) -> (status: Int, body: String) {
        lock.withLock {
            requests += 1
            sentVersions.append(expected)
            if rewriteBeforeRequest.contains(requests) { version += 1 }
            if !unversioned, let expected, expected != String(version) {
                return (409, String(data: try! JSONSerialization.data(withJSONObject: [
                    "error": ["code": "body_rewritten", "message": "The body was rewritten since that version; read it again from the start."],
                    "version": version, "total": total
                ]), encoding: .utf8)!)
            }
            let letter = version == 1 ? "x" : "y"
            let boundedEnd = min(end, total)
            let length = max(0, boundedEnd - start)
            let body = invalidBoundary && boundedEnd < total ? String(repeating: letter, count: max(0, length - 1)) + "\u{FFFD}" : String(repeating: letter, count: length)
            var answer: [String: Any] = [
                "sessionId": "demo", "bodyRef": "body-ref", "start": start, "end": boundedEnd,
                "total": total, "body": body, "truncated": boundedEnd < total
            ]
            if !unversioned { answer["version"] = version }
            return (200, String(data: try! JSONSerialization.data(withJSONObject: answer), encoding: .utf8)!)
        }
    }
}

private final class RetainedBodyURLProtocol: URLProtocol, @unchecked Sendable {
    static let state = RetainedBodyState()
    override class func canInit(with request: URLRequest) -> Bool { request.url?.path == "/api/v1/session-stream-body" }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() { served(answer) }

    private func answer() {
        let components = URLComponents(url: request.url!, resolvingAgainstBaseURL: false)!
        let query = Dictionary(uniqueKeysWithValues: components.queryItems!.map { ($0.name, $0.value ?? "") })
        let start = Int(query["start"]!)!
        let end = Int(query["end"]!)!
        let (status, body) = Self.state.response(start: start, end: end, expected: query["version"])
        client?.urlProtocol(self, didReceive: HTTPURLResponse(url: request.url!, statusCode: status, httpVersion: nil, headerFields: ["Content-Type": "application/json"])!, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(body.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }
    override func stopLoading() {}
}

@MainActor
private final class IOSSelectionProbe {
    var selectedID: String?
    var detailID: String?

    func refresh(_ id: String, delay: Duration) async {
        try? await Task.sleep(for: delay)
        guard sessionLoadIsCurrent(id, selectedID: selectedID) else { return }
        detailID = id
    }
}

private actor EventConnectionProbe {
    private var connected = false
    private var events = 0

    func markConnected() {
        connected = true
    }

    func markEvent() {
        events += 1
    }

    func result() -> (connected: Bool, events: Int) {
        (connected, events)
    }
}

private actor CatalogConnectionProbe {
    private var connected = false
    private var sequence: UInt64 = 0
    private var type = ""
    func markConnected() { connected = true }
    func mark(_ event: CatalogStreamEvent) { sequence = event.seq; type = event.type }
    func result() -> (connected: Bool, sequence: UInt64, type: String) { (connected, sequence, type) }
}

private final class EmptyEventStreamURLProtocol: URLProtocol, @unchecked Sendable {
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() { served(answer) }

    private func answer() {
        let response = HTTPURLResponse(
            url: request.url!,
            statusCode: 200,
            httpVersion: "HTTP/1.1",
            headerFields: ["Content-Type": "text/event-stream"]
        )!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}

private final class CatalogEventStreamURLProtocol: URLProtocol, @unchecked Sendable {
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() { served(answer) }

    private func answer() {
        XCTAssertEqual(request.url?.path, "/api/v1/catalog-events")
        XCTAssertEqual(request.value(forHTTPHeaderField: "Last-Event-ID"), "41")
        let response = HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: ["Content-Type": "text/event-stream"])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data("data: {\"stream\":\"catalog\",\"seq\":42,\"type\":\"session.upserted\",\"data\":{}}\n\n".utf8))
        client?.urlProtocolDidFinishLoading(self)
    }
    override func stopLoading() {}
}

private final class FlakyConnectionState: @unchecked Sendable {
    private let lock = NSLock()
    private var versions = 0
    private var streamConnected = false

    var versionRequests: Int {
        lock.lock()
        defer { lock.unlock() }
        return versions
    }

    var connected: Bool {
        lock.lock()
        defer { lock.unlock() }
        return streamConnected
    }

    func nextVersionRequest() -> Int {
        lock.lock()
        defer { lock.unlock() }
        versions += 1
        return versions
    }

    func markConnected() {
        lock.lock()
        streamConnected = true
        lock.unlock()
    }

    func reset() {
        lock.lock()
        versions = 0
        streamConnected = false
        lock.unlock()
    }
}

private final class FlakyConnectionURLProtocol: URLProtocol, @unchecked Sendable {
    static let state = FlakyConnectionState()

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() { served(answer) }

    private func answer() {
        if answeredProjectActivity() { return }
        let path = request.url?.path ?? ""
        if path == "/api/v1/version", Self.state.nextVersionRequest() == 1 {
            respond(status: 503, body: #"{"error":"offline"}"#)
            return
        }
        if path == "/api/v1/version" {
            respond(status: 200, body: #"{"protocol":2,"minimumProtocol":1,"maximumProtocol":2}"#)
            return
        }
        if path == "/api/v1/snapshot" {
            respond(status: 200, body: #"{"updatedAt":"now","eventCursor":0,"daemon":{"running":true},"surfaces":[],"sessions":[],"totalSessions":0,"queue":[],"channels":[],"relays":[],"history":[],"codexRecentHours":5}"#)
            return
        }
        if path == "/api/v1/events" {
            Self.state.markConnected()
            let response = HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: ["Content-Type": "text/event-stream"])!
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: Data(": connected\n\n".utf8))
            return
        }
        respond(status: 404, body: #"{"error":"not found"}"#)
    }

    override func stopLoading() {}

    private func respond(status: Int, body: String) {
        let response = HTTPURLResponse(url: request.url!, statusCode: status, httpVersion: "HTTP/1.1", headerFields: ["Content-Type": "application/json"])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(body.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }
}

private final class IncompatibleConnectionURLProtocol: URLProtocol, @unchecked Sendable {
    static let requests = RequestRecorder()
    nonisolated(unsafe) static var version = #"{"protocol":3,"minimumProtocol":3,"maximumProtocol":3}"#

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() { served(answer) }

    private func answer() {
        Self.requests.record(request)
        let response = HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: ["Content-Type": "application/json"])!
        let body = Self.version
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(body.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}

private final class RequestRecorder: @unchecked Sendable {
    private let lock = NSLock()
    private var requests: [String] = []

    func record(_ request: URLRequest) {
        lock.lock()
        defer { lock.unlock() }
        requests.append("\(request.httpMethod ?? "GET") \(request.url?.host ?? "")\(request.url?.path ?? "")")
    }

    func snapshot() -> [String] {
        lock.lock()
        defer { lock.unlock() }
        return requests
    }

    func reset() {
        lock.lock()
        defer { lock.unlock() }
        requests.removeAll()
    }
}

private final class AttachmentState: @unchecked Sendable {
    private let lock = NSLock()
    private var oversized = false
    private var auth = ""
    private var session = ""
    private var attachment = ""
    var authorization: String { lock.withLock { auth } }
    var sessionID: String { lock.withLock { session } }
    var attachmentID: String { lock.withLock { attachment } }
    func reset(oversized: Bool) {
        lock.withLock {
            self.oversized = oversized
            auth = ""
            session = ""
            attachment = ""
        }
    }
    func record(_ request: URLRequest) {
        lock.withLock {
            auth = request.value(forHTTPHeaderField: "Authorization") ?? ""
            let query = URLComponents(url: request.url!, resolvingAgainstBaseURL: false)?.queryItems ?? []
            session = query.first(where: { $0.name == "sessionId" })?.value ?? ""
            attachment = query.first(where: { $0.name == "id" })?.value ?? ""
        }
    }
    func response() -> (Int, Data, [String: String]) {
        lock.withLock { oversized ? (413, Data(), [:]) : (200, Data([137, 80, 78, 71]), ["Content-Length": "4"]) }
    }
}

private final class AttachmentURLProtocol: URLProtocol, @unchecked Sendable {
    static let state = AttachmentState()
    override class func canInit(with request: URLRequest) -> Bool { request.url?.path == "/api/v1/session-attachment" }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() { served(answer) }

    private func answer() {
        Self.state.record(request)
        let (status, body, headers) = Self.state.response()
        client?.urlProtocol(self, didReceive: HTTPURLResponse(url: request.url!, statusCode: status, httpVersion: nil, headerFields: headers)!, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: body)
        client?.urlProtocolDidFinishLoading(self)
    }
    override func stopLoading() {}
}

private final class ReplacementURLProtocol: URLProtocol, @unchecked Sendable {
    static let recorder = RequestRecorder()

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() { served(answer) }

    private func answer() {
        Self.recorder.record(request)
        let paired = request.url?.path == "/api/v1/pair"
        let host = request.url?.host?.split(separator: ".").first.map(String.init) ?? ""
        let body = paired
            ? #"{"device":{"id":"new-device","name":"Phone","scopes":["read","control"],"createdAt":"now","pushEnabled":false},"token":"new-token","protocol":1,"host":{"id":"h\#(host)","name":"\#(host)"}}"#
            : #"{"ok":true}"#
        let response = HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: ["Content-Type": "application/json"])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(body.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}
