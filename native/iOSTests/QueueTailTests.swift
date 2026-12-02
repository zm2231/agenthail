import XCTest
@testable import Agenthail

final class QueueTailTests: XCTestCase {
    private let start = Date(timeIntervalSince1970: 1_800_000_000)

    private func row(_ id: Int64, status: String = "pending", message: String = "m", author: String? = "person", operation: String? = nil, lastError: String? = nil) throws -> QueueState {
        var object: [String: Any] = ["id": id, "sessionId": "s", "target": "t", "message": message, "status": status, "attempts": 0, "queuedAt": "2026-11-04T10:00:00.000000000Z", "evidence": "queued"]
        if let author { object["author"] = author }
        if let lastError { object["lastError"] = lastError }
        if let operation { object["operation"] = operation }
        var item = try JSONDecoder().decode(QueueState.self, from: JSONSerialization.data(withJSONObject: object))
        item.hostID = "computer"
        return item
    }

    private func user(_ text: String, at timestamp: String = "2026-11-04T10:00:30Z", truncated: Bool = false) throws -> TimelineItem {
        let object: [String: Any] = ["id": UUID().uuidString, "kind": "message", "role": "user", "title": "You", "text": text, "timestamp": timestamp, "truncated": truncated]
        return try JSONDecoder().decode(TimelineItem.self, from: JSONSerialization.data(withJSONObject: object))
    }

    private func envelope(_ body: String) -> String {
        #"<cross-session-message from="uds:/tmp/a.sock" from-name="agenthail/claude: @helper">"# + body + "</cross-session-message>"
    }

    func testAWaitingAndAFailedRowShowOthersDont() throws {
        var tail = QueueTail()
        try tail.update(active: [row(1), row(2, status: "inflight"), row(3, status: "dead"), row(4, status: "delivered"), row(5, status: "canceled"), row(6, operation: "goal-set")], timeline: [], now: start)
        XCTAssertEqual(tail.rows.map(\.item.id), [1, 2, 3])
    }

    func testADeliveredRowStaysUntilItsTimelineRowArrivesWithoutADuplicate() throws {
        var tail = QueueTail()
        try tail.update(active: [row(1, message: "go")], timeline: [], now: start)
        tail.update(active: [], timeline: [], now: start.addingTimeInterval(1))
        XCTAssertEqual(tail.rows.map(\.item.id), [1], "no gap between the queue row and the timeline row")
        XCTAssertNotNil(tail.rows.first?.leavingSince)
        try tail.update(active: [], timeline: [user("go")], now: start.addingTimeInterval(2))
        XCTAssertTrue(tail.rows.isEmpty, "no duplicate once the timeline has it")
    }

    private func notice(_ id: Int64, _ raw: String, line: String) throws -> QueueState {
        var item = try row(id, message: raw, author: "agenthail")
        item.shown = line
        return item
    }

    private func noticeEvent(_ text: String, line: String) throws -> TimelineItem {
        let object: [String: Any] = ["id": UUID().uuidString, "kind": "event", "role": "system", "title": "Agenthail", "text": text, "shown": line, "timestamp": "2026-11-04T10:00:30Z", "truncated": false]
        return try JSONDecoder().decode(TimelineItem.self, from: JSONSerialization.data(withJSONObject: object))
    }

    func testADeliveredNoticeLeavesWithoutHidingARowThatReadsTheSame() throws {
        let line = "@w is waiting on you: pick a name"
        let first = "[agenthail] \(line)\nAnswer it: agenthail_answer {\"id\":\"q1\"}"
        let second = "[agenthail] \(line)\nAnswer it: agenthail_answer {\"id\":\"q2\"}"
        var tail = QueueTail()
        try tail.update(active: [notice(1, first, line: line), notice(2, second, line: line), row(3, message: line)], timeline: [noticeEvent(second, line: line)], now: start)
        XCTAssertEqual(tail.rows.map(\.item.id), [1, 3], "only the notice that arrived leaves; one with the same line and a plain message stay")
    }

    func testANoticeThatReadsTheSameDoesNotClearAQueuedCommandLineSend() throws {
        var sent = try row(1, message: "[agenthail] Checks failed.", author: nil)
        sent.sourceSessionId = "agenthail-cli"
        sent.shown = "Checks failed."
        for queued in [sent, InboxPage.qualified(sent, host: "computer")] {
            var tail = QueueTail()
            try tail.update(active: [queued], timeline: [noticeEvent("[agenthail] Checks failed.", line: "Checks failed.")], now: start)
            XCTAssertEqual(tail.rows.map(\.item.id), [1], "a notice with the same words is not the command line's message (source \(queued.sourceSessionId ?? ""))")
        }
    }

    func testANoticeDeliveredLateStillLeavesOnItsArrival() throws {
        let line = "@w is waiting on you: pick a name"
        let queued = "[agenthail] \(line)\nAnswer it: agenthail_answer {}"
        let arrived = "[agenthail] (sent 12 min ago) \(line)\nAnswer it: agenthail_answer {}"
        var tail = QueueTail()
        try tail.update(active: [notice(1, queued, line: line)], timeline: [noticeEvent(arrived, line: "(sent 12 min ago) \(line)")], now: start)
        XCTAssertTrue(tail.rows.isEmpty, "the sent-ago mark the delivery adds does not keep the row")
        XCTAssertEqual(QueueTail.noticeBody(#"<agenthail-notice kind="wait">(sent 2 h ago) news</agenthail-notice>"#), "news")
        var claude = QueueTail()
        try claude.update(active: [notice(1, queued, line: line)], timeline: [noticeEvent("(sent 12 min ago) \(line)\nAnswer it: agenthail_answer {}", line: "(sent 12 min ago) \(line)")], now: start)
        XCTAssertTrue(claude.rows.isEmpty, "a Claude transcript drops the notice tag; the row still leaves")
        XCTAssertEqual(QueueTail.noticeBody("[agenthail] (sent 2 h ago) Ask: was it (sent 5 min ago) yet?"), "Ask: was it (sent 5 min ago) yet?", "only the delivery's own mark is dropped")
    }

    private func sent(_ id: Int64, _ message: String, from source: String) throws -> QueueState {
        var item = try row(id, message: message, author: "")
        item.sourceSessionId = source
        return item
    }

    private func peer(_ text: String, sender: String = "agenthail/codex: @builder", truncated: Bool = false) throws -> TimelineItem {
        let object: [String: Any] = ["id": UUID().uuidString, "kind": "message", "role": "peer", "origin": "peer", "sender": sender, "title": sender, "text": text, "timestamp": "2026-11-04T10:00:30Z", "truncated": truncated]
        return try JSONDecoder().decode(TimelineItem.self, from: JSONSerialization.data(withJSONObject: object))
    }

    func testAnAgentsMessageLeavesWhenItArrivesAsTheirsAndNotThePersons() throws {
        var tail = QueueTail()
        try tail.update(active: [sent(1, "Run the suite.", from: "builder"), row(2, message: "Run the suite.")], timeline: [], now: start)
        tail.update(active: [], timeline: [], now: start.addingTimeInterval(1))
        try tail.update(active: [], timeline: [peer("Run the suite.")], now: start.addingTimeInterval(2))
        XCTAssertEqual(tail.rows.map(\.item.id), [2], "the agent's message leaves; the person's row with the same words waits for its own")
        try tail.update(active: [], timeline: [peer("Run the suite."), user("Run the suite.")], now: start.addingTimeInterval(3))
        XCTAssertTrue(tail.rows.isEmpty)

        var mine = QueueTail()
        try mine.update(active: [sent(1, "Run the suite.", from: "builder"), row(2, message: "Run the suite.")], timeline: [user("Run the suite.")], now: start)
        XCTAssertEqual(mine.rows.map(\.item.id), [1], "the person's message does not clear the agent's row")
    }

    func testAnAgentsMessageLeavesWhateverRouteCarriedIt() throws {
        let cases: [(QueueState, TimelineItem, String)] = [
            (try sent(1, envelope("Rebase on main."), from: "helper"), try peer("Rebase on main.", sender: "agenthail/claude: @helper"), "a Claude envelope"),
            (InboxPage.qualified(try sent(1, "Rebase on main.", from: "helper"), host: "computer"), try peer("Rebase on main."), "a session on another computer"),
            (try sent(1, "[from @lead via #ops] Deploy at noon.", from: "lead"), try peer("Deploy at noon.", sender: "@lead"), "a channel post"),
            (try sent(1, "Rebase on main.", from: "helper"), try peer("(sent 12 min ago) Rebase on main."), "a late delivery"),
            (try sent(1, String(repeating: "long ", count: 400), from: "helper"), try peer(String(repeating: "long ", count: 100), truncated: true), "a cut transcript row"),
            (try sent(1, "[agenthail relay hops=1 from=@a] Done.", from: "helper"), try peer("[agenthail relay hops=1 from=@a] (sent 15 min ago) Done."), "a late relay"),
        ]
        for (queued, arrived, route) in cases {
            var tail = QueueTail()
            tail.update(active: [queued], timeline: [arrived], now: start)
            XCTAssertTrue(tail.rows.isEmpty, "\(route) leaves the queue once it arrives")
        }
        var other = QueueTail()
        try other.update(active: [sent(1, "Rebase on main.", from: "helper")], timeline: [peer("Rebase on dev.")], now: start)
        XCTAssertEqual(other.rows.map(\.item.id), [1], "different words keep the row")
    }

    func testTwoAgentsWithTheSameWordsEachLeaveOnTheirOwnDelivery() throws {
        var tail = QueueTail()
        try tail.update(active: [sent(1, "Ready.", from: "first"), sent(2, "Ready.", from: "second")], timeline: [], now: start)
        let ready = try peer("Ready.")
        try tail.update(active: [sent(1, "Ready.", from: "first")], timeline: [ready], now: start.addingTimeInterval(1))
        XCTAssertEqual(tail.rows.map(\.item.id), [1], "the delivered row leaves, not the older one still waiting")
        try tail.update(active: [sent(1, "Ready.", from: "first")], timeline: [ready], now: start.addingTimeInterval(2))
        XCTAssertEqual(tail.rows.map(\.item.id), [1], "a message that cleared one row does not clear another on the next refresh")
        try tail.update(active: [], timeline: [ready, peer("Ready.")], now: start.addingTimeInterval(3))
        XCTAssertTrue(tail.rows.isEmpty, "the other row leaves on its own arrival")
    }

    func testAMessageArrivingBeforeTheQueueSaysWhichWasSentClearsNeitherOfTwoLikeRows() throws {
        var tail = QueueTail()
        let ready = try peer("Ready.")
        try tail.update(active: [sent(1, "Ready.", from: "first"), sent(2, "Ready.", from: "second")], timeline: [ready], now: start)
        XCTAssertEqual(tail.rows.map(\.item.id), [1, 2], "either could be the one that arrived, so both wait for the queue")
        try tail.update(active: [sent(1, "Ready.", from: "first")], timeline: [ready], now: start.addingTimeInterval(1))
        XCTAssertEqual(tail.rows.map(\.item.id), [1], "once the queue shows the second was sent, it takes the message")
    }

    func testAPersonsChannelPostLeavesWhicheverWayItArrives() throws {
        var post = try row(1, message: "[from Ada via #ops] Ship it.")
        post.sourceSessionId = "agenthail-person"
        for arrived in [try user("Ship it."), try user("[from Ada via #ops] Ship it."), try peer("Ship it.", sender: "Ada")] {
            var tail = QueueTail()
            tail.update(active: [post], timeline: [arrived], now: start)
            XCTAssertTrue(tail.rows.isEmpty, "a channel post arriving as \(arrived.role ?? "") leaves")
        }
    }

    func testAnotherSendersLikeMessageDoesNotClearARowItNeverSaw() throws {
        var first = try sent(1, "Ready.", from: "first")
        first.senderNames = ["@first", "first"]
        var tail = QueueTail()
        tail.update(active: [first], timeline: [try peer("Ready.", sender: "agenthail/codex: @second")], now: start)
        XCTAssertEqual(tail.rows.map(\.item.id), [1], "a reopened conversation keeps the first agent's row when only the second's words arrived")
        tail.update(active: [first], timeline: [try peer("Ready.", sender: "Agenthail CLI")], now: start)
        XCTAssertEqual(tail.rows.map(\.item.id), [1], "the command line's words do not clear an agent's row")
        tail.update(active: [first], timeline: [try peer("Ready.", sender: "agenthail/claude: @first")], now: start)
        XCTAssertTrue(tail.rows.isEmpty, "its own sender's message clears it, whichever route named it")

        var cli = QueueTail()
        try cli.update(active: [sent(2, "Ready.", from: "agenthail-cli")], timeline: [peer("Ready.", sender: "agenthail/codex: @second"), peer("Ready.", sender: "agenthail/claude: Agenthail CLI")], now: start)
        XCTAssertEqual(cli.rows.map(\.item.id), [2], "an agent's words, even from one titled like the command line, do not clear a command line row")
        try cli.update(active: [sent(2, "Ready.", from: "agenthail-cli")], timeline: [peer("Ready.", sender: QueueTail.commandLineSender)], now: start)
        XCTAssertTrue(cli.rows.isEmpty, "the command line's own arrival clears it")

        var unnamed = try sent(5, "Ready.", from: "shadowed")
        unnamed.senderNames = []
        var ambiguous = QueueTail()
        ambiguous.update(active: [unnamed], timeline: [try peer("Ready.", sender: "agenthail/claude: Anyone")], now: start)
        XCTAssertEqual(ambiguous.rows.map(\.item.id), [5], "a row whose sender no name can single out is left to its departure")

        let unnamedArrival = try JSONDecoder().decode(TimelineItem.self, from: JSONSerialization.data(withJSONObject: ["id": "nameless", "kind": "message", "role": "peer", "title": "Agent", "text": "Ready.", "timestamp": "2026-11-04T10:00:30Z", "truncated": false] as [String: Any]))
        var named = try sent(6, "Ready.", from: "first")
        named.senderNames = ["first"]
        var nameless = QueueTail()
        try nameless.update(active: [unnamed, named, sent(7, "Ready.", from: "agenthail-cli")], timeline: [unnamedArrival], now: start)
        XCTAssertEqual(nameless.rows.map(\.item.id), [5, 6, 7], "a message with no sender clears no row whose sender is known")
        var older = QueueTail()
        try older.update(active: [sent(8, "Ready.", from: "first")], timeline: [unnamedArrival], now: start)
        XCTAssertTrue(older.rows.isEmpty, "rows from a daemon that names no senders still match on their words")

        var channel = QueueTail()
        try channel.update(active: [sent(3, "[from the Agenthail CLI via #ops] Ready.", from: "")], timeline: [peer("Ready.", sender: "@second")], now: start)
        XCTAssertEqual(channel.rows.map(\.item.id), [3], "another poster's words do not clear a channel row that names its poster")

        var quoted = try sent(4, "[from @lead via #ops] Ready.", from: "first")
        quoted.senderNames = ["@first", "first"]
        var direct = QueueTail()
        direct.update(active: [quoted], timeline: [try peer("Ready.", sender: "@lead")], now: start)
        XCTAssertEqual(direct.rows.map(\.item.id), [4], "words that quote a channel label are judged by the session that sent them")
        direct.update(active: [quoted], timeline: [try peer("Ready.", sender: "agenthail/claude: Fix the flaky test"), try peer("Ready.", sender: "agenthail/codex: @first")], now: start)
        XCTAssertTrue(direct.rows.isEmpty, "its own sender's arrival clears it")
    }

    func testATitleShapedLikeASenderLabelIsNotAnotherSendersName() throws {
        var labelled = try sent(1, "Ready.", from: "labelled")
        labelled.senderNames = ["agenthail/codex: Bob", "labelled"]
        var bob = try sent(2, "Ready.", from: "bob")
        bob.senderNames = ["Bob", "bob"]
        var tail = QueueTail()
        tail.update(active: [labelled, bob], timeline: [try peer("Ready.", sender: "agenthail/claude: Bob")], now: start)
        XCTAssertEqual(tail.rows.map(\.item.id), [1], "Bob's message clears Bob's row only")
        tail.update(active: [labelled], timeline: [try peer("Ready.", sender: "agenthail/claude: Bob"), try peer("Ready.", sender: "agenthail/codex: agenthail/codex: Bob")], now: start)
        XCTAssertTrue(tail.rows.isEmpty, "the session titled like a label clears on its own arrival")
    }

    func testACommandLineSendLeavesWhenItArrives() throws {
        for source in ["agenthail-cli", "computer::agenthail-cli"] {
            var tail = QueueTail()
            try tail.update(active: [sent(1, "[agenthail] Checks failed.", from: source), sent(2, "The nightly build finished.", from: source)], timeline: [peer("Checks failed.", sender: "Agenthail CLI"), peer("(sent 11 min ago) The nightly build finished.", sender: QueueTail.commandLineSender)], now: start)
            XCTAssertTrue(tail.rows.isEmpty, "both command line sends left (source \(source))")
        }
    }

    func testACommandLineNoticeLeavesOnlyForItsOwnArrival() throws {
        let raw = #"<agenthail-notice kind="limit-resume">Your usage limit has reset.</agenthail-notice>"#
        var cli = try sent(1, raw, from: "agenthail-cli")
        cli.shown = "Usage limit reset"
        var fromCLI = try noticeEvent("Your usage limit has reset.", line: "Usage limit reset")
        fromCLI.sender = QueueTail.commandLineSender
        let fromAgenthail = try noticeEvent("Your usage limit has reset.", line: "Usage limit reset")

        var tail = QueueTail()
        tail.update(active: [cli], timeline: [fromCLI], now: start)
        XCTAssertTrue(tail.rows.isEmpty, "the command line's notice leaves when it arrives")

        var system = QueueTail()
        system.update(active: [cli], timeline: [fromAgenthail], now: start)
        XCTAssertEqual(system.rows.map(\.item.id), [1], "Agenthail's own notice with the same words is not the command line's")

        var own = QueueTail()
        try own.update(active: [notice(2, raw, line: "Usage limit reset")], timeline: [fromCLI], now: start)
        XCTAssertEqual(own.rows.map(\.item.id), [2], "the command line's notice does not clear Agenthail's")
    }

    func testTheTimelineArrivingBeforeTheQueueUpdatesShowsNoDuplicate() throws {
        var tail = QueueTail()
        try tail.update(active: [row(1, message: "go")], timeline: [user("go")], now: start)
        XCTAssertTrue(tail.rows.isEmpty)
    }

    func testARowThatNeverMatchesLeavesOnTheClock() throws {
        var tail = QueueTail()
        try tail.update(active: [row(1, message: "go")], timeline: [], now: start)
        tail.update(active: [], timeline: [], now: start)
        XCTAssertEqual(tail.nextDeparture, start.addingTimeInterval(QueueTail.leavesAfter))
        tail.update(active: [], timeline: [], now: start.addingTimeInterval(QueueTail.leavesAfter - 1))
        XCTAssertEqual(tail.rows.count, 1)
        tail.update(active: [], timeline: [], now: start.addingTimeInterval(QueueTail.leavesAfter))
        XCTAssertTrue(tail.rows.isEmpty, "a row can't stay stuck")
    }

    func testAnEnvelopedAgentMessageMatchesItsTimelineRow() throws {
        var tail = QueueTail()
        try tail.update(active: [row(1, message: envelope("ready"), author: "agent")], timeline: [], now: start)
        tail.update(active: [], timeline: [], now: start.addingTimeInterval(1))
        try tail.update(active: [], timeline: [user(envelope("ready"))], now: start.addingTimeInterval(2))
        XCTAssertTrue(tail.rows.isEmpty)
    }

    func testALongMessageMatchesItsCutTimelineRow() throws {
        let long = String(repeating: "Café ", count: 3000)
        let cut = String(decoding: Array(long.utf8)[..<(16 * 1024 - 2)], as: UTF8.self)
        var tail = QueueTail()
        try tail.update(active: [row(1, message: long)], timeline: [], now: start)
        tail.update(active: [], timeline: [], now: start.addingTimeInterval(1))
        try tail.update(active: [], timeline: [user(cut)], now: start.addingTimeInterval(2))
        XCTAssertEqual(tail.rows.count, 1, "an uncut row still needs the whole text")
        try tail.update(active: [], timeline: [user(cut, truncated: true)], now: start.addingTimeInterval(3))
        XCTAssertTrue(tail.rows.isEmpty)
    }

    func testAnOlderIdenticalMessageIsNotTheDeliveredRow() throws {
        var tail = QueueTail()
        try tail.update(active: [row(1, message: "go")], timeline: [user("go", at: "2026-11-04T09:00:00Z")], now: start)
        XCTAssertEqual(tail.rows.count, 1)
    }

    func testOneTimelineRowClearsOneOfTwoIdenticalMessages() throws {
        var tail = QueueTail()
        try tail.update(active: [row(1, message: "go"), row(2, message: "go")], timeline: [user("go")], now: start)
        XCTAssertEqual(tail.rows.map(\.item.id), [2])
    }

    func testAFailedRowStaysEvenIfTheTimelineMatchesIt() throws {
        var tail = QueueTail()
        try tail.update(active: [row(1, status: "dead", message: "go")], timeline: [user("go")], now: start.addingTimeInterval(600))
        XCTAssertEqual(tail.rows.map(\.item.id), [1], "an unknown outcome stays up for review")
        XCTAssertNil(tail.nextDeparture)
    }

    func testAFreshTailAfterReopeningHoldsNoLeavingRow() throws {
        var tail = QueueTail()
        try tail.update(active: [row(1)], timeline: [], now: start)
        tail.update(active: [], timeline: [], now: start)
        XCTAssertFalse(tail.rows.isEmpty)
        tail = QueueTail()
        tail.update(active: [], timeline: [], now: start)
        XCTAssertTrue(tail.rows.isEmpty)
    }

    func testADroppedRowStaysOutWhileAStaleListStillHasIt() throws {
        var tail = QueueTail()
        let item = try row(1)
        tail.update(active: [item], timeline: [], now: start)
        tail.drop(try XCTUnwrap(tail.rows.first))
        XCTAssertTrue(tail.rows.isEmpty)
        tail.update(active: [item], timeline: [], now: start)
        XCTAssertTrue(tail.rows.isEmpty, "it doesn't come back from a stale list")
        tail.update(active: [], timeline: [], now: start)
        XCTAssertTrue(tail.rows.isEmpty, "and doesn't come back as leaving")
    }

    func testASteeredRowStaysUntilTheModelTakesIt() throws {
        var tail = QueueTail()
        let item = try row(1, message: "go")
        tail.update(active: [item], timeline: [], turnRunning: true, now: start)
        tail.steered(try XCTUnwrap(tail.rows.first), now: start)
        tail.update(active: [item], timeline: [], turnRunning: true, now: start.addingTimeInterval(1))
        XCTAssertEqual(tail.rows.map(\.item.id), [1], "a stale list doesn't make it a queued row again")
        XCTAssertNotNil(tail.rows.first?.leavingSince)
        tail.update(active: [], timeline: [], turnRunning: true, now: start.addingTimeInterval(1800))
        XCTAssertEqual(tail.rows.count, 1, "a long tool run can hold the next model request for many minutes")
        try tail.update(active: [], timeline: [user("go")], turnRunning: true, now: start.addingTimeInterval(1801))
        XCTAssertTrue(tail.rows.isEmpty, "no duplicate once the timeline has it")
    }

    func testASteeredRowLeavesAfterTheTurnEndsIfNothingMatches() throws {
        var tail = QueueTail()
        try tail.update(active: [row(1, message: "go")], timeline: [], turnRunning: true, now: start)
        tail.steered(try XCTUnwrap(tail.rows.first), now: start)
        let ended = start.addingTimeInterval(600)
        tail.update(active: [], timeline: [], turnRunning: true, now: ended.addingTimeInterval(-5))
        tail.update(active: [], timeline: [], turnRunning: false, now: ended)
        XCTAssertEqual(tail.nextDeparture, ended.addingTimeInterval(QueueTail.leavesAfter), "the clock starts when the turn ends")
        tail.update(active: [], timeline: [], turnRunning: false, now: ended.addingTimeInterval(QueueTail.leavesAfter - 1))
        XCTAssertEqual(tail.rows.count, 1)
        tail.update(active: [], timeline: [], turnRunning: false, now: ended.addingTimeInterval(QueueTail.leavesAfter))
        XCTAssertTrue(tail.rows.isEmpty, "it can't stay stuck once the turn is over")
    }

    func testASteerFinishingAfterTheTurnEndedLeavesEightSecondsLater() throws {
        var tail = QueueTail()
        let item = try row(1, message: "go")
        tail.update(active: [item], timeline: [], turnRunning: false, now: start)
        tail.steered(try XCTUnwrap(tail.rows.first), now: start)
        tail.update(active: [], timeline: [], turnRunning: false, now: start.addingTimeInterval(QueueTail.leavesAfter - 1))
        XCTAssertEqual(tail.rows.count, 1)
        tail.update(active: [], timeline: [], turnRunning: false, now: start.addingTimeInterval(QueueTail.leavesAfter))
        XCTAssertTrue(tail.rows.isEmpty, "the clock isn't started a second time")
    }

    func testAPlainDeliveredRowKeepsItsShortClockWhileATurnRuns() throws {
        var tail = QueueTail()
        try tail.update(active: [row(1, message: "go")], timeline: [], turnRunning: true, now: start)
        tail.update(active: [], timeline: [], turnRunning: true, now: start.addingTimeInterval(1))
        tail.update(active: [], timeline: [], turnRunning: true, now: start.addingTimeInterval(1 + QueueTail.leavesAfter))
        XCTAssertTrue(tail.rows.isEmpty)
    }

    func testAPeerIsNamedTheWayTheDaemonNamesIt() {
        for (sender, name) in [("agenthail/claude: @helper", "@helper"), ("agenthail/claude: worker", "worker"), ("agenthail/codex: Fix the build", "Fix the build"), ("uds:/tmp/a.sock", "uds:/tmp/a.sock"), ("agenthail/claude: ", "agenthail/claude:")] {
            XCTAssertEqual(PeerEnvelope(sender: sender, body: "m").senderName, name)
        }
    }

    func testAnActionFailureFromTheLastSessionDoesNotShowOnTheNextOne() {
        var tail = QueueTail()
        let earlier = tail.generation
        tail.report("failed", from: earlier)
        XCTAssertEqual(tail.problem, "failed")
        tail = QueueTail()
        tail.report("late failure", from: earlier)
        XCTAssertNil(tail.problem)
    }

    func testRowsReadOldestToNewestWhicheverRanksKeptThem() throws {
        var tail = QueueTail()
        try tail.update(active: [row(1, message: "mine"), row(2, message: envelope("a"), author: "agent"), row(3, status: "dead")], timeline: [], now: start)
        XCTAssertEqual(tail.shown.map(\.item.id), [1, 2, 3], "the transcript stays in delivery order")
        XCTAssertEqual(tail.lastShownID, tail.shown.last?.id)
    }

    func testTheCapShowsThreeWithTheRestCounted() throws {
        var tail = QueueTail()
        try tail.update(active: (1...5).map { try row(Int64($0)) }, timeline: [], now: start)
        XCTAssertEqual(tail.shown.map(\.item.id), [3, 4, 5])
        XCTAssertEqual(tail.hiddenCount, 2)
        XCTAssertEqual(tail.lastShownID, TranscriptRowID.queue("computer/5"))
        tail.expanded = true
        XCTAssertEqual(tail.shown.count, 5)
        XCTAssertEqual(tail.hiddenCount, 0)
    }

    func testPeerRowsCountButDontOutrankThePersonsOwn() throws {
        var tail = QueueTail()
        try tail.update(active: [row(1, message: "mine"), row(2, message: envelope("a"), author: "agent"), row(3, message: envelope("b"), author: "agent"), row(4, message: envelope("c"), author: "agent"), row(5, message: envelope("d"), author: "agent")], timeline: [], now: start)
        XCTAssertEqual(tail.shown.map(\.item.id), [1, 4, 5])
        XCTAssertEqual(tail.hiddenCount, 2)
    }

    func testAFailedRowSaysItNeedsReviewAndLeavesTheAnswerToItsAsk() throws {
        let dead = QueueTail.Row(item: try row(1, status: "dead"))
        XCTAssertEqual(dead.controls, .answer, "a failed row offers only its ask's answer")
        XCTAssertEqual(dead.heading, "Delivery needs review")
        XCTAssertEqual(dead.reason, "It may already have reached the agent. Check the session before you answer what to do with it.")
        let failed = try row(2, status: "dead", lastError: "delivery outcome is unknown: the connection dropped")
        XCTAssertEqual(QueueTail.Row(item: failed).reason, "delivery outcome is unknown: the connection dropped")
        XCTAssertNil(QueueTail.Row(item: try row(3)).reason, "a waiting row gives no reason")
    }

    func testOnlyAWaitingRowOffersSteerAndItsMenu() throws {
        XCTAssertEqual(QueueTail.Row(item: try row(1)).controls, .waiting)
        XCTAssertEqual(QueueTail.Row(item: try row(1)).heading, "Queued")
        let delivering = QueueTail.Row(item: try row(2, status: "inflight"))
        XCTAssertEqual(delivering.controls, QueueTail.Row.Controls.none)
        XCTAssertEqual(delivering.heading, "Delivering")
        let leaving = QueueTail.Row(item: try row(3, status: "dead"), leavingSince: start)
        XCTAssertEqual(leaving.controls, QueueTail.Row.Controls.none, "a row on its way out offers nothing")
        XCTAssertEqual(leaving.heading, "Delivering")
    }

    func testAPeerRowIsHeadedByItsSender() throws {
        let peer = QueueTail.Row(item: try row(1, message: envelope("Check the release notes."), author: "agent"))
        XCTAssertEqual(peer.heading, "Queued · From @helper")
        XCTAssertFalse(peer.isOwn)
    }

    func testAFailedRowOutranksWaitingRows() throws {
        var tail = QueueTail()
        try tail.update(active: [row(1, status: "dead"), row(2), row(3), row(4), row(5)], timeline: [], now: start)
        XCTAssertEqual(tail.shown.map(\.item.id), [1, 4, 5])
    }
}
