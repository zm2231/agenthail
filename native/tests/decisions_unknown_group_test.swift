@testable import AgenthailHelpers
import Foundation

@main
struct DecisionsUnknownGroupTest {
    static func check(_ condition: Bool, _ message: String) {
        if !condition {
            print("FAIL: " + message)
            exit(1)
        }
    }

    static func main() {
        let page = #"""
        {"decisions":[
          {"key":"review:shared:p:W33","group":"review","sessionId":"c1","projectId":"shared:p","kind":"review","reason":"Merged and pushed","since":"2026-11-26T14:52:46.000000000Z","answerable":false,"workItem":"W33","workTitle":"Pairing","ledgerKey":"shared:p","phase":"check","proof":{"pass":0,"fail":0,"pending":0}},
          {"key":"stopped:s1","group":"stopped","sessionId":"s1","kind":"stopped","reason":"Turn failed","answerable":false},
          {"key":"ask:s2","group":"waiting","sessionId":"s2","kind":"ask","reason":"Pick one","answerable":true},
          {"key":"x:s6","group":"waiting","sessionId":"s6","kind":"something-new","reason":"r","answerable":false},
          {"key":"x:s3","group":"later","sessionId":"s3","kind":"someday","reason":"r","answerable":false}
        ],"leadHandling":[
          {"sessionId":"s4","heldBy":"lead","role":"lead","reason":"r"},
          {"sessionId":"s5","heldBy":"lead"}
        ]}
        """#
        do {
            let decoded = try JSONDecoder().decode(DecisionsPage.self, from: Data(page.utf8))
            let kept = decoded.decisions.map(\.sessionId).filter { $0 != "c1" }
            check(kept == ["s1", "s2", "s6"], "an entry in a group this app does not know is skipped, the rest stay in order: \(decoded.decisions.map(\.sessionId))")
        } catch {
            check(false, "the page decodes: \(error)")
        }
        do {
            let leadOnly = try JSONDecoder().decode(DecisionsPage.self, from: Data(#"{"decisions":[],"leadHandling":[{"sessionId":"far","heldBy":"lead","role":"lead","reason":"Ready for review","workItem":"W3","ledgerKey":"repo:web"}]}"#.utf8))
            var inbox = DecisionInbox()
            inbox.add(leadOnly, host: "") { $0 }
            check(inbox.isEmpty, "work only a lead is handling leaves the person's inbox empty")
            _ = try JSONDecoder().decode(DecisionsPage.self, from: Data(#"{"decisions":[]}"#.utf8))
        } catch {
            check(false, "a page with or without leadHandling decodes: \(error)")
        }
        for broken in [#"[]"#, #"{"leadHandling":[]}"#, #"{"decisions":null,"leadHandling":[]}"#] {
            check((try? JSONDecoder().decode(DecisionsPage.self, from: Data(broken.utf8))) == nil, "a page that is not a decisions page still fails: \(broken)")
        }
        print("ok")
    }
}
