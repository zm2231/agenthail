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
        expect(AuditFacts.content(shownEntry) == raw && AuditFacts.content(olderEntry) == raw, "a history row's details keep the agent's full text")
        expect(AuditFacts.noticeLine(shownEntry) == news && AuditFacts.noticeLine(olderEntry) == nil, "a notice's history row shows its line at a glance; other rows add nothing")
        expect(DeliveryOutcome.recent([shownEntry]).first?.detail == news, "a delivery outcome shows the notice's line")
        expect(DeliveryOutcome.recent([olderEntry]).first?.detail == raw, "an older delivery outcome shows its message")

        let inbox = decode(InboxMessage.self, #"{"id":3,"sessionId":"s1","target":"claude/w","sourceSessionId":"agenthail","source":"Agenthail","message":\#(json(raw)),"shown":\#(json(news)),"status":"delivered","evidence":"delivered","pending":false,"createdAt":"2026-12-02T06:00:00Z"}"#)
        let olderInbox = decode(InboxMessage.self, #"{"id":4,"sessionId":"s1","target":"claude/w","source":"builder","message":"ping","status":"delivered","evidence":"delivered","pending":false,"createdAt":"2026-12-02T06:00:00Z"}"#)
        expect(inbox.shownMessage == news && inbox.message == raw, "an inbox notice shows its line and keeps its text")
        expect(olderInbox.shownMessage == "ping", "an inbox message without shown shows its message")

        let event = decode(TimelineItem.self, #"{"id":"e1","kind":"event","role":"system","origin":"agenthail-notice","title":"Agenthail","text":\#(json(raw)),"shown":\#(json(news)),"truncated":false,"agent":{"direction":"in","kind":"notice","peer":"Agenthail","summary":\#(json(news))}}"#)
        guard case .agent(let entry) = TranscriptBlock.build([event], foldAgents: false).first?.kind else {
            expect(false, "a daemon notice builds an agent row")
            return
        }
        expect(entry.agent.summary == news, "the collapsed agent row reads as the notice's line: \(entry.agent.summary)")
        expect(entry.item.text == raw && entry.item.shown == news, "the expanded row and its copy action keep the agent's full text")
        let other = TimelineItem(id: "e3", kind: event.kind, role: event.role, title: event.title, text: raw.replacingOccurrences(of: "q1", with: "q2"), timestamp: nil, callId: nil, status: nil, truncated: false, truncationReason: nil, bodyRef: nil, agent: event.agent, shown: news)
        let again = TimelineItem(id: "e4", kind: event.kind, role: event.role, title: event.title, text: raw, timestamp: nil, callId: nil, status: nil, truncated: false, truncationReason: nil, bodyRef: nil, agent: event.agent, shown: news)
        let distinct = TranscriptBlock.build([event, other], foldAgents: false).compactMap { block -> String? in
            if case .agent(let entry) = block.kind { return entry.item.text }
            return nil
        }
        expect(distinct == [raw, other.text], "notices that share a line but not their text stay separate rows: \(distinct)")
        let same = TranscriptBlock.build([event, again], foldAgents: false)
        if case .agent(let entry) = same.first?.kind {
            expect(same.count == 1 && entry.repeats == 2, "identical notices still count as one row: \(same.map(\.kind))")
        } else {
            expect(false, "identical notices build one agent row")
        }
        let short = "[agenthail] Your question was answered by its default"
        expect(AgentRowStyle.expandable(text: short, shown: "Your question was answered by its default", truncated: false, files: 0), "a one-line notice whose line differs from its text opens to its full text")
        expect(!AgentRowStyle.expandable(text: "Back online.", shown: "Back online.", truncated: false, files: 0) && !AgentRowStyle.expandable(text: "Back online.", truncated: false, files: 0), "a short row whose line is its text has nothing to open")
        var bare = event
        bare.agent = nil
        guard case .notice(let line) = TranscriptBlock.build([bare]).first?.kind else {
            expect(false, "a notice event without an agent record builds a notice row")
            return
        }
        expect(line == "Agenthail: \(news)", "a notice event row shows the line: \(line)")
        let plain = decode(TimelineItem.self, #"{"id":"e2","kind":"event","title":"Agenthail","text":"Compacted","truncated":false}"#)
        expect(plain.shown == nil && plain.eventLine == "Agenthail: Compacted", "an event without shown reads as its text")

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
