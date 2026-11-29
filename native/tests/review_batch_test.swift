@testable import AgenthailHelpers
import Foundation

final class ReviewActionDaemon: URLProtocol, @unchecked Sendable {
    nonisolated(unsafe) static var bodies: [[String: Any]] = []
    nonisolated(unsafe) static var refusal: String?
    nonisolated(unsafe) static var code = "stale"
    nonisolated(unsafe) static var paths: [String] = []

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        var data = request.httpBody ?? Data()
        if data.isEmpty, let stream = request.httpBodyStream {
            stream.open()
            var buffer = [UInt8](repeating: 0, count: 4096)
            while stream.hasBytesAvailable {
                let read = stream.read(&buffer, maxLength: buffer.count)
                if read <= 0 { break }
                data.append(buffer, count: read)
            }
            stream.close()
        }
        Self.paths.append(request.url?.path ?? "")
        if let body = try? JSONSerialization.jsonObject(with: data) as? [String: Any] { Self.bodies.append(body) }
        let refused = request.httpMethod == "POST" ? Self.refusal : nil
        let reply = refused.map { #"{"error":{"code":"\#(Self.code)","message":"\#($0)"}}"# } ?? "{}"
        let response = HTTPURLResponse(url: request.url!, statusCode: refused == nil ? 200 : 409, httpVersion: nil, headerFields: ["Content-Type": "application/json"])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(reply.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}

@main
struct ReviewBatchTest {
    static func check(_ condition: Bool, _ message: String) {
        if !condition {
            print("FAIL: " + message)
            exit(1)
        }
    }

    static let page = #"""
    {"decisions":[
      {"key":"review:repo:web","group":"review","sessionId":"","projectId":"web-app","kind":"review","reason":"2 to review","since":"2026-11-28T10:00:00Z","answerable":false,"ledgerKey":"repo:web","projectName":"web-app",
       "reviews":[
         {"workItem":"W1","title":"Sign-in remembers you","holder":"h1","submit":2,"since":"2026-11-28T10:00:00Z","asked":"keep me signed in","brief":{"changed":"You stay signed in","see":"Close and reopen the app","checked":"Reopened the installed app twice","by":"h1","at":"2026-11-28T10:05:00Z"},"phase":"check","parent":"W0","proof":{"pass":2,"fail":0,"pending":1},"prs":[{"url":"https://example.test/pr/7","number":7,"title":"Remember sign-in"}]},
         {"workItem":"W2","title":"Faster search","since":"2026-11-28T11:00:00Z","brief":null,"passed":"Ship it now or after the release?"}
       ]},
      {"key":"review:repo:old:W9","group":"review","sessionId":"c9","kind":"review","reason":"Merged and pushed","answerable":false,"workItem":"W9","ledgerKey":"repo:old"},
      {"key":"ask:a1","group":"waiting","sessionId":"s1","kind":"ask","reason":"Pick one","answerable":true}
    ],"leadHandling":[
      {"sessionId":"h2","heldBy":"lead","role":"lead","reason":"Fix a flaky test","workItem":"W3","ledgerKey":"repo:web"},
      {"sessionId":"h2","heldBy":"lead","role":"lead","reason":"Tidy the logs","workItem":"W4","ledgerKey":"repo:web"}
    ]}
    """#

    static func main() async {
        let decoded: DecisionsPage
        do {
            decoded = try JSONDecoder().decode(DecisionsPage.self, from: Data(page.utf8))
        } catch {
            check(false, "the page decodes: \(error)")
            return
        }
        var inbox = DecisionInbox()
        let older = inbox.add(decoded, host: "forge") { $0.contains("::") ? $0 : "forge::" + $0 }
        check(older, "a page with a review from an older computer says so, so the Inbox can name that computer")
        guard let batch = inbox.items(in: .review).first else {
            check(false, "the review batch is listed: \(inbox.decisions.map(\.key))")
            return
        }
        check(batch.key == "review:repo:web" && batch.id == batch.key, "a batch is keyed on its ledger: \(batch.key)")
        check(batch.sessionId.isEmpty, "a batch names no session: \(batch.sessionId)")
        check(batch.reviewTitle == "web-app" && batch.ledgerKey == "repo:web", "a batch carries its project and ledger")
        check(batch.reviewHost == "forge", "a paired computer's batch is decided there: \(String(describing: batch.reviewHost))")
        check(batch.reviewItems.map(\.workItem) == ["W1", "W2"], "its items stay oldest first")
        let first = batch.reviewItems[0], second = batch.reviewItems[1]
        check(first.holder == "forge::h1", "a holder is read as that computer's session: \(String(describing: first.holder))")
        check(second.holder == nil, "an item nobody holds names no holder")
        check(first.asked == "keep me signed in", "the person's own words come through")
        check(first.briefRows.map(\.label) == ["What changed for you", "How to see it", "What was checked live, and how"], "the brief reads in its three rows")
        check(first.briefRows.map(\.text) == ["You stay signed in", "Close and reopen the app", "Reopened the installed app twice"], "each row holds its words")
        check(second.brief == nil && second.briefRows.isEmpty, "an item without a brief shows none")
        check(second.passed == "Ship it now or after the release?", "the lead's question comes through")
        check(first.parent == "W0" && first.phase == "check" && first.phaseLine == "Phase: Check", "an item's parent and phase come through: \(String(describing: first.parent)) \(String(describing: first.phase))")
        check(first.brief?.by == "forge::h1" && first.brief?.atDate != nil, "a brief says who wrote it, as that computer's session, and when: \(String(describing: first.brief?.by))")
        check(second.parent == nil && second.phaseLine == nil, "an item without a parent or phase names neither")
        check(first.proofLine == "Checks: 2 passed, 1 not run", "checks read plainly: \(String(describing: first.proofLine))")
        check(first.prs?.first?.label == "#7 Remember sign-in", "a pull request reads by number and title")
        check(inbox.items(in: .waiting).count == 1, "other decisions stay")
        check(inbox.items(in: .review).count == 1, "a review from an older computer with nothing to decide is left out: \(inbox.items(in: .review).map(\.key))")
        check(!inbox.decisions.contains { $0.sessionId == "forge::h2" } && inbox.decisions.count == 2, "work a lead holds is not in the person's inbox: \(inbox.decisions.map(\.key))")

        var local = DecisionInbox()
        local.add(decoded, host: "") { $0 }
        var current = DecisionInbox()
        var currentPage = decoded
        currentPage.decisions.removeAll { $0.ledgerKey == "repo:old" }
        check(!current.add(currentPage, host: "") { $0 }, "a current computer's page names nothing to update")
        check(DecisionInbox.olderReviewsNote("forge") == "Update Agenthail on forge to see its reviews here.", "the note says how to see them")
        check(local.items(in: .review).first?.reviewHost == nil, "this computer's batch names no host")

        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [ReviewActionDaemon.self]
        let api = AgenthailAPI(baseURL: URL(string: "http://agenthail.test")!, token: "t", session: URLSession(configuration: configuration))
        do {
            try await api.workReview(ledgerKey: "repo:web", workItems: ["W1", "W2"], verdict: .approve, host: "forge")
            try await api.workReview(ledgerKey: "repo:web", workItems: ["W2"], verdict: .reject, note: "Show me the search on a big project")
        } catch {
            check(false, "the actions post: \(error)")
        }
        let bodies = ReviewActionDaemon.bodies
        check(bodies.count == 2, "both actions reached the daemon: \(bodies.count)")
        check(bodies[0]["action"] as? String == "work-review" && bodies[0]["ledgerKey"] as? String == "repo:web", "approve names the action and ledger: \(bodies[0])")
        check(bodies[0]["workItems"] as? [String] == ["W1", "W2"] && bodies[0]["verdict"] as? String == "approve" && bodies[0]["host"] as? String == "forge", "approve all sends every item to its computer: \(bodies[0])")
        check(bodies[0]["note"] == nil, "approve sends no note")
        check(bodies[1]["workItems"] as? [String] == ["W2"] && bodies[1]["verdict"] as? String == "reject" && bodies[1]["note"] as? String == "Show me the search on a big project", "send back names one item with its note: \(bodies[1])")
        check(bodies[1]["host"] == nil, "this computer's review names no host")
        let partWay = "Approved W1. W2 is no longer in review."
        ReviewActionDaemon.refusal = partWay
        do {
            try await api.workReview(ledgerKey: "repo:web", workItems: ["W1", "W2"], verdict: .approve)
            check(false, "a refused approval does not read as done")
        } catch {
            check(AgenthailAPIError.userMessage(error) == partWay, "an approval that stopped part way shows the daemon's words: \(AgenthailAPIError.userMessage(error))")
        }
        check(first.submit == 2 && second.submit == nil, "each item carries the submit it is on, and an older computer's names none")
        check(WorkReview.submits(batch.reviewItems, workItems: ["W1"], verdict: .approve) == ["W1": 2], "a review names the submit the person read")
        check(WorkReview.submits(batch.reviewItems, workItems: ["W1", "W2"], verdict: .approve) == nil, "a batch with an item that lists no submit sends none, as before")
        ReviewActionDaemon.refusal = nil
        ReviewActionDaemon.bodies = []
        do {
            try await api.workReview(ledgerKey: "repo:web", workItems: ["W1"], verdict: .approve, submits: ["W1": 2])
        } catch {
            check(false, "an approval with submits posts: \(error)")
        }
        check(ReviewActionDaemon.bodies.first?["submits"] as? [String: Int] == ["W1": 2], "the submits reach the daemon: \(ReviewActionDaemon.bodies)")
        check(bodies.allSatisfy { $0["submits"] == nil }, "an action without submits sends none")

        let movedOn = "W1 was sent back and submitted again since submit 2."
        ReviewActionDaemon.refusal = movedOn
        ReviewActionDaemon.code = "moved_on"
        ReviewActionDaemon.paths = []
        let model = await AgenthailModel(connecting: false, api: api)
        let shownBatch = batch
        let failure = await model.reviewWork(shownBatch, workItems: ["W1"], verdict: .approve, read: shownBatch.reviewItems)
        check(failure == movedOn, "a review of a submit the item moved on from shows the daemon's words: \(String(describing: failure))")
        check(ReviewActionDaemon.bodies.last?["submits"] as? [String: Int] == ["W1": 2], "the app's review names the submit of the batch it showed: \(String(describing: ReviewActionDaemon.bodies.last))")
        for _ in 0..<50 where !ReviewActionDaemon.paths.contains("/api/v1/decisions") { try? await Task.sleep(for: .milliseconds(20)) }
        check(ReviewActionDaemon.paths.contains("/api/v1/decisions"), "the batch reloads after it was refused: \(ReviewActionDaemon.paths)")
        check(DecisionInbox.sendBackNote("  \n ") == nil && DecisionInbox.sendBackNote(" more ") == "more", "a send back needs words")
        print("ok")
    }
}
