@testable import AgenthailHelpers
import Foundation

@main
struct NoticeShownTest {
    static let raw = "[agenthail] @w is waiting on you: pick a name\nAnswer it: agenthail_answer {\"id\":\"q1\"}"
    static let news = "@w is waiting on you: pick a name"

    static func decode<T: Decodable>(_ type: T.Type, _ json: String) -> T {
        try! JSONDecoder().decode(type, from: Data(json.utf8))
    }

    static func json(_ value: String) -> String {
        String(data: try! JSONEncoder().encode(value), encoding: .utf8)!
    }

    static func queue(shown: String?) -> QueueState {
        let field = shown.map { #","shown":\#(json($0))"# } ?? ""
        return decode(QueueState.self, #"{"id":1,"sessionId":"s1","target":"claude/w","message":\#(json(raw))\#(field),"status":"dead","attempts":2,"queuedAt":"2026-12-02T06:00:00Z","historical":false,"evidence":"unknown","sourceSessionId":"agenthail"}"#)
    }

    static func history(shown: String?) -> HistoryState {
        let field = shown.map { #","shown":\#(json($0))"# } ?? ""
        return decode(HistoryState.self, #"{"id":2,"createdAt":"2026-12-02T06:00:00Z","kind":"delivered","sessionId":"s1","sourceSessionId":"agenthail","target":"claude/w","message":\#(json(raw))\#(field),"evidence":"delivered"}"#)
    }

    static func main() {
        let shownRow = queue(shown: news)
        let olderRow = queue(shown: nil)
        expect(shownRow.shownMessage == news && PeerEnvelope(shownRow.shownMessage).summary == news, "a queued notice shows its line for the person: \(shownRow.shownMessage)")
        expect(shownRow.message == raw, "the queued notice keeps the agent's text for copying and details")
        expect(olderRow.shownMessage == raw, "a row from a daemon without shown shows its message")
        expect(queue(shown: "").shownMessage == raw, "an empty shown falls back to the message")

        let shownEntry = history(shown: news)
        let olderEntry = history(shown: nil)
        expect(AuditFacts.content(shownEntry) == news, "a delivered notice's history row shows its line: \(AuditFacts.content(shownEntry))")
        expect(AuditFacts.content(olderEntry) == raw, "an older history row shows its message")
        expect(DeliveryOutcome.recent([shownEntry]).first?.detail == news, "a delivery outcome shows the notice's line")
        expect(DeliveryOutcome.recent([olderEntry]).first?.detail == raw, "an older delivery outcome shows its message")

        let inbox = decode(InboxMessage.self, #"{"id":3,"sessionId":"s1","target":"claude/w","sourceSessionId":"agenthail","source":"Agenthail","message":\#(json(raw)),"shown":\#(json(news)),"status":"delivered","evidence":"delivered","pending":false,"createdAt":"2026-12-02T06:00:00Z"}"#)
        let olderInbox = decode(InboxMessage.self, #"{"id":4,"sessionId":"s1","target":"claude/w","source":"builder","message":"ping","status":"delivered","evidence":"delivered","pending":false,"createdAt":"2026-12-02T06:00:00Z"}"#)
        expect(inbox.shownMessage == news && inbox.message == raw, "an inbox notice shows its line and keeps its text")
        expect(olderInbox.shownMessage == "ping", "an inbox message without shown shows its message")

        let event = decode(TimelineItem.self, #"{"id":"e1","kind":"event","role":"system","origin":"agenthail-notice","title":"Agenthail","text":\#(json(raw)),"shown":\#(json(news)),"truncated":true,"bodyRef":"b1","agent":{"direction":"in","kind":"notice","peer":"Agenthail","summary":\#(json(news))}}"#)
        expect(event.text == news && !event.truncated && event.bodyRef == nil, "a notice in the transcript reads as its line, whole: \(event)")
        expect(event.copiedText == raw, "copying a notice gives the agent's full text")
        guard case .agent(let entry) = TranscriptBlock.build([event], foldAgents: false).first?.kind else {
            expect(false, "a daemon notice builds an agent row")
            return
        }
        expect(entry.item.text == news && entry.agent.summary == news && entry.item.copiedText == raw, "the agent row shows the line and copies the full text: \(entry.item)")
        let plain = decode(TimelineItem.self, #"{"id":"e2","kind":"event","title":"Agenthail","text":\#(json(raw)),"truncated":true,"bodyRef":"b2"}"#)
        expect(plain.text == raw && plain.truncated && plain.bodyRef == "b2" && plain.shown == nil && plain.copiedText == raw, "an event without shown is decoded as sent")

        let exchange = decode(ExchangeState.self, #"{"user":\#(json(raw)),"shown":\#(json(news)),"assistant":"ok","timestamp":"2026-12-02T06:00:00Z","origin":"agenthail-notice"}"#)
        let olderExchange = decode(ExchangeState.self, #"{"user":"fix it","assistant":"ok","timestamp":"2026-12-02T06:00:00Z"}"#)
        expect(exchange.shownUser == news && exchange.user == raw && olderExchange.shownUser == "fix it", "an exchange shows a notice prompt as its line and keeps its text")
        print("notice shown tests passed")
    }

    static func expect(_ condition: Bool, _ message: String) {
        if !condition {
            FileHandle.standardError.write(Data("FAIL: \(message)\n".utf8))
            exit(1)
        }
    }
}
