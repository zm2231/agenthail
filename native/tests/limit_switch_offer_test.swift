@testable import AgenthailHelpers
import Foundation

@main
struct LimitSwitchOfferTest {
    static func main() {
        let offered = try! JSONDecoder().decode(LimitResumeState.self, from: Data(#"{"state":"waiting","switchTo":{"account":"claude-team.json","label":"team@example.com","reason":"the most room on its proxy"}}"#.utf8))
        expect(offered.switchTo?.account == "claude-team.json", "the offer's account decodes")
        expect(offered.switchTo?.name == "team@example.com", "an offer is named by its label")
        expect(offered.switchTo?.reason == "the most room on its proxy", "the offer's reason decodes")
        let unnamed = try! JSONDecoder().decode(LimitResumeState.self, from: Data(#"{"state":"waiting","switchTo":{"account":"claude-spare.json"}}"#.utf8))
        expect(unnamed.switchTo?.name == "claude-spare.json", "an offer without a label is named by its account")
        let plain = try! JSONDecoder().decode(LimitResumeState.self, from: Data(#"{"state":"waiting","switchTo":null}"#.utf8))
        expect(plain.switchTo == nil, "a stop without an offer has none")
        expect(plain.label == "Usage limit reached", "a stop with no reset says the limit was reached: \(plain.label)")
        let reset = try! JSONDecoder().decode(LimitResumeState.self, from: Data(#"{"state":"waiting","resetsAt":"2026-09-12T18:20:00Z"}"#.utf8))
        expect(reset.label.hasPrefix("Usage limit, resets "), "a stop names its reset: \(reset.label)")
        print("limit switch offer tests passed")
    }

    static func expect(_ condition: Bool, _ message: String) {
        if !condition {
            FileHandle.standardError.write(Data("FAIL limit_switch_offer_test: \(message)\n".utf8))
            exit(1)
        }
    }
}
