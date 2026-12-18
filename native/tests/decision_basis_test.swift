@testable import AgenthailHelpers
import Foundation

@main
struct DecisionBasisTest {
    @MainActor
    static func main() {
        let json = #"{"permissionMode":"","requests":[{"id":"ask-d","kind":"ask","tool":"","title":"Run the full corpus?","questions":[{"question":"Run the full corpus?","header":"","multiSelect":false,"options":[{"id":"1","label":"Run it","description":""}],"suggested":0}],"alwaysAllow":false,"ask":{"title":"Run the full corpus?","questions":[],"decision":{"ledgerKey":"repo:widget","questionId":"Q1","revision":2,"current":true,"decides":"spending","decider":"person","text":"Run the full corpus?","recommendation":"Run it","options":[{"label":"Run it","does":"about $40"}],"views":[{"sessionId":"s1","name":"method","version":3,"title":"","url":"/api/v1/session-view?name=method"}],"comments":[{"id":"n1","revision":2,"text":"cost?","by":"person","at":"2026-12-17T00:00:00Z"}],"revisions":[{"revision":2,"text":"Run the full corpus?","changed":"listed the 12 unreadable sources"}],"asker":"builder","work":{"id":"W1","text":"full run","type":"model-run","sections":{"cost":"$40","method":"read then extract","zeta":"z"},"assumptions":[{"id":"A1","claim":"the reader opens PDFs","check":"pilot of 20","kill":true,"status":"confirmed"}]},"intent":{"words":[{"id":"u1","text":"run it all","ts":"x"}],"preserves":["the labels"]}}}}]}"#
        let request = try! JSONDecoder().decode(SessionRequests.self, from: Data(json.utf8)).requests[0]
        guard let basis = request.basis else { fatalError("the request carries its decision's basis") }
        check(basis.kindLabel == "Spending" && basis.revision == 2 && basis.current && basis.recommendation == "Run it", "the decision's kind, revision and recommendation decode")
        check(basis.views.first?.shownTitle == "method" && basis.views.first?.pin == DecisionViewPin(sessionId: "s1", name: "method", version: 3), "a view without a title shows its name, and pins its version")
        check(basis.sections.map(\.title) == ["Method", "Cost", "zeta"], "scoping sections come in their order, unknown ones last: \(basis.sections.map(\.title))")
        check(basis.work?.assumptions.first?.kill == true && basis.intent?.preserves == ["the labels"], "assumptions and what must not change decode")
        check(basis.openComments == 1 && DecisionInbox.recommended(request) == nil, "an open comment holds back the recommended answer")
        let plain = try! JSONDecoder().decode(SessionRequests.self, from: Data(json.replacingOccurrences(of: #","ask":{"#, with: #","other":{"#).utf8)).requests[0]
        check(plain.basis == nil && DecisionInbox.recommended(plain) != nil, "an ask without a decision has no basis and keeps its recommendation")
        check(DecisionInbox.viewSession("s1", routedAs: "mac::s1") == "mac::s1" && DecisionInbox.viewSession("s1", routedAs: "s1") == "s1", "a view is read through the same host route as its decision")
        print("decision basis ok")
    }

    static func check(_ condition: Bool, _ message: String) {
        if !condition { fatalError(message) }
    }
}
