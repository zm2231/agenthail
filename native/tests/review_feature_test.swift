@testable import AgenthailHelpers
import Foundation

@main
struct ReviewFeatureTest {
    static func check(_ condition: Bool, _ message: String) {
        if !condition {
            print("FAIL: " + message)
            exit(1)
        }
    }

    static let page = #"""
    {"decisions":[
      {"key":"review:repo:widget","group":"review","sessionId":"","kind":"review","reason":"2 to review","answerable":false,"ledgerKey":"repo:widget","projectName":"Widget",
       "reviews":[
         {"workItem":"W5","title":"Imports run in the window you pick","holder":"h1","feature":true,"passed":"Try it on your phone",
          "brief":{"changed":"Imports wait for your window","see":"Settings, then Imports","checked":"Picked Monday on the live app","by":"h1"},
          "items":[
            {"workItem":"W6","title":"store the window","holder":"h2","brief":{"changed":"The window is saved","see":"-","checked":"-","by":"h2"}},
            {"workItem":"W7","title":"wait for the window","holder":"h2","brief":null}
          ]},
         {"workItem":"W9","title":"Faster search","holder":"h1","brief":null}
       ]}
    ],"leadHandling":[]}
    """#

    static func main() {
        let decoded: DecisionsPage
        do {
            decoded = try JSONDecoder().decode(DecisionsPage.self, from: Data(page.utf8))
        } catch {
            check(false, "the page decodes: \(error)")
            return
        }
        var inbox = DecisionInbox()
        inbox.add(decoded, host: "forge") { $0.contains("::") ? $0 : "forge::" + $0 }
        guard let batch = inbox.items(in: .review).first else { return check(false, "the batch is listed") }
        check(batch.reviewItems.map(\.workItem) == ["W5", "W9"], "a feature is one top-level entry and its items are not repeated beside it: \(batch.reviewItems.map(\.workItem))")
        let feature = batch.reviewItems[0], plain = batch.reviewItems[1]
        check(feature.feature == true && feature.featureItems.map(\.workItem) == ["W6", "W7"], "a feature lists its items: \(feature.featureItems.map(\.workItem))")
        check(plain.feature == nil && plain.featureItems.isEmpty, "a plain item has no items")
        check(feature.featureItems.map(\.holder) == ["forge::h2", "forge::h2"] && feature.featureItems[0].brief?.by == "forge::h2", "an item's holder and brief writer are read as that computer's sessions")
        check(feature.featureItems[0].brief?.changed == "The window is saved" && feature.featureItems[1].brief == nil, "each item keeps its own brief")
        check(WorkReview.featureSummary(2) == "2 items in this feature, approved with it" && WorkReview.featureSummary(1) == "1 item in this feature, approved with it", "the items read as approved with the feature")
        check(batch.reviewItems.map(\.workItem) == ["W5", "W9"], "Approve all names the top-level entries, so a feature covers its items")
        check(WorkReview.ids(batch.reviewItems) == ["W5", "W6", "W7", "W9"], "a batch's ids name every entry and every item under a feature")
        var again = feature.featureItems[1]
        let first = again.round
        again.since = "2026-11-28T12:00:00Z"
        check(again.round != first && again.id == feature.featureItems[1].id, "an item that comes back into review is a new round of the same item")
        print("ok")
    }
}
