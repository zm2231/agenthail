@testable import AgenthailHelpers
import Foundation

@main
struct SessionDisplayVectorsTest {
    static let fixture = URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        .appendingPathComponent("scripts/fixtures/session-display-vectors.json")

    @MainActor
    static func main() throws {
        let vectors = try JSONSerialization.jsonObject(with: Data(contentsOf: fixture)) as! [String: Any]
        let now = TimestampParser.date(vectors["now"] as! String)!
        let base = vectors["base"] as! [String: Any]
        var failures: [String] = []
        for vector in vectors["cases"] as! [[String: Any]] {
            let name = vector["name"] as! String
            let fields = base.merging(vector["patch"] as! [String: Any]) { $1 }
            let session = try JSONDecoder().decode(SessionState.self, from: JSONSerialization.data(withJSONObject: fields))
            let want = vector["kind"] as! String
            let got = SessionDisplayKind.of(session, now: now)
            if got.rawValue != want { failures.append("\(name): Swift says \(got.rawValue), vectors say \(want)") }
            let kind = SessionDisplayKind(rawValue: want)!
            if !SessionRowTime.status(session, now: now).hasPrefix(kind == .idle ? SessionDisplayKind.label(session, now: now) : kind == .limited ? session.limitLabel ?? kind.label : kind.label) {
                failures.append("\(name): the row says \(SessionRowTime.status(session, now: now)), not \(want)")
            }
            let header = SessionDisplayKind.label(session, now: now)
            let agrees = switch kind {
            case .unavailable, .queued, .offline: header == kind.label
            case .working: header.hasPrefix("Working")
            case .waiting: header == (session.waitingPlace?.label ?? "Waiting on you")
            case .limited: header == (session.limitLabel ?? "Usage limit")
            case .stopped: header == "Stopped"
            case .finishing: header == "Waiting on background work"
            case .idle: header == (session.archived == true ? "Archived" : SessionDisplayKind.turnLabel(session.turnState) ?? (session.open ? "Idle" : "Closed"))
            }
            if !agrees { failures.append("\(name): the header says \(header), not \(want)") }
            if session.archived != true, session.turnState != nil, !SessionRowTime.status(session, now: now).hasPrefix(SessionDisplayKind.turnLabel(session.turnState)!) {
                failures.append("\(name): a row with no daemon word says \(SessionRowTime.status(session, now: now)), not its turn's word")
            }
            if session.archived != true, vector["need"] == nil, let turn = session.turnState, let shown = vector["shown"] as? [String: String], SessionDisplayKind.turnLabel(turn) != shown["label"] {
                failures.append("\(name): Swift reads the turn as \(SessionDisplayKind.turnLabel(turn) ?? "nothing"), the daemon as \(shown["label"]!)")
            }
            if session.archived == true, SessionFacts.presenceLabel(session, now: now) != "Archived" {
                failures.append("\(name): the row detail says \(SessionFacts.presenceLabel(session, now: now)), not Archived")
            }
            if kind != .idle && kind != .queued && SessionFacts.presenceLabel(session, now: now) != SessionDisplayKind.label(session, now: now) {
                failures.append("\(name): the row detail says \(SessionFacts.presenceLabel(session, now: now)), not \(want)")
            }
            if let shown = vector["shown"] as? [String: String] {
                var shownFields = fields
                shownFields["display"] = shown
                let row = try JSONDecoder().decode(SessionState.self, from: JSONSerialization.data(withJSONObject: shownFields))
                let label = shown["label"]!
                if SessionDisplayKind.of(row, now: now).rawValue != shown["kind"] { failures.append("\(name): Swift says \(SessionDisplayKind.of(row, now: now).rawValue) over the daemon's \(shown["kind"]!)") }
                if SessionDisplayKind.label(row, now: now) != label { failures.append("\(name): the header says \(SessionDisplayKind.label(row, now: now)), not the daemon's \(label)") }
                if !SessionRowTime.status(row, now: now).hasPrefix(label) { failures.append("\(name): the row says \(SessionRowTime.status(row, now: now)), not the daemon's \(label)") }
                let plain = shown["kind"] == "idle" && ["Ready", "Closed"].contains(label)
                if !plain, SessionFacts.presenceLabel(row, now: now) != label { failures.append("\(name): the row detail says \(SessionFacts.presenceLabel(row, now: now)), not the daemon's \(label)") }
                if SessionRowNote.text(row, now: now) != (plain ? nil : label) { failures.append("\(name): the row note says \(SessionRowNote.text(row, now: now) ?? "nothing"), not \(plain ? "nothing" : label)") }
                var older = row
                older.display = nil
                if SessionDisplayKind.of(older, now: now).rawValue != want { failures.append("\(name): without the daemon's label Swift says \(SessionDisplayKind.of(older, now: now).rawValue), not \(want)") }
                if LeadCrew.stateLabel(row, now: now) != label { failures.append("\(name): the crew says \(LeadCrew.stateLabel(row, now: now)), not the daemon's \(label)") }
                if let need = vector["need"] as? [String: String] {
                    var needFields = shownFields
                    if let attention = need["attention"] { needFields["attention"] = ["kind": attention, "reason": ""] }
                    if let holder = need["heldBy"] { needFields["heldByName"] = holder }
                    let needRow = try JSONDecoder().decode(SessionState.self, from: JSONSerialization.data(withJSONObject: needFields))
                    let wants = need["attention"].map { $0 != "replacedRequest" } ?? false
                    if needRow.needsPerson != wants || LeadCrew.needsYou([needRow]) != (wants ? 1 : 0) {
                        failures.append("\(name): the crew counts it as needing the person \(LeadCrew.needsYou([needRow])) times, the daemon says \(wants)")
                    }
                    if let holder = need["heldBy"], needRow.waitsOn != holder { failures.append("\(name): the composer says it waits on \(needRow.waitsOn), not \(holder)") }
                    var unnamed = needRow
                    unnamed.heldByName = nil
                    unnamed.display = nil
                    if unnamed.waitsOn != (wants ? "you" : SessionState.unknownHolder) { failures.append("\(name): a row read from its detail says it waits on \(unnamed.waitsOn)") }
                }
                var drained = row
                drained.queueCount = 0
                drained.waitingOn = nil
                let after = SessionDisplayKind.overlaid(drained, over: row)
                if SessionDisplayKind.local(drained, now: now) != SessionDisplayKind.local(row, now: now), after.display != nil {
                    failures.append("\(name): a live change that moves the row keeps the daemon's label")
                }
            }
            let patch = vector["patch"] as! [String: Any]
            if patch["host"] == nil, patch["queueCount"] == nil {
                let detailFields: [String: Any] = ["session": fields, "archived": fields["archived"] ?? false, "exchanges": [], "capabilities": fields["capabilities"]!, "readOnly": false, "readOnlyReason": "", "limitResume": fields["limitResume"] ?? NSNull(), "ask": fields["ask"] ?? NSNull()]
                let detail = try JSONDecoder().decode(SessionDetail.self, from: JSONSerialization.data(withJSONObject: detailFields))
                if let shown = vector["shown"] as? [String: String] {
                    var settledFields = detailFields
                    settledFields["display"] = shown
                    settledFields["turnState"] = fields["turnState"] ?? NSNull()
                    let settled = try JSONDecoder().decode(SessionDetail.self, from: JSONSerialization.data(withJSONObject: settledFields))
                    let said = SessionDisplayKind.label(settled.sessionState(open: true), now: now)
                    if said != shown["label"] { failures.append("\(name): a session known only by its detail says \(said), not the daemon's \(shown["label"]!)") }
                }
                let fromDetail = SessionDisplayKind.of(detail.sessionState(open: true), now: now)
                if fromDetail.rawValue != want { failures.append("\(name): a session known only by its detail says \(fromDetail.rawValue), not \(want)") }
                var stale = detailFields
                stale["ask"] = ["id": "ask-stale", "origin": "question", "title": "Which port?", "routedTo": "person"]
                var reread = try JSONDecoder().decode(SessionDetail.self, from: JSONSerialization.data(withJSONObject: stale))
                reread.liveState = detail.liveState
                let fromReread = SessionDisplayKind.of(reread.sessionState(open: true), now: now)
                if fromReread.rawValue != want { failures.append("\(name): a detail reread over a stale question says \(fromReread.rawValue), not \(want)") }
                let warmed = SessionDisplayKind.of(SessionStore.live(reread, session).sessionState(open: true), now: now)
                if warmed.rawValue != want { failures.append("\(name): a cached detail warmed from its row says \(warmed.rawValue), not \(want)") }
            }
        }
        for label in ["Ready", "Done"] {
            var asked = base
            asked["ask"] = ["id": "ask-2", "origin": "agent", "title": "Ship it?", "routedTo": "person"]
            asked["display"] = ["kind": "idle", "label": label]
            let setAside = try JSONDecoder().decode(SessionState.self, from: JSONSerialization.data(withJSONObject: asked))
            if LeadCrew.stateLabel(setAside, now: now) != label { failures.append("an ask the person set aside reads \(LeadCrew.stateLabel(setAside, now: now)) in the crew, not the daemon's \(label)") }
            asked["attention"] = ["kind": "ask", "reason": "Ship it?"]
            let open = try JSONDecoder().decode(SessionState.self, from: JSONSerialization.data(withJSONObject: asked))
            if LeadCrew.stateLabel(open, now: now) != "Needs you" { failures.append("an ask waiting on the person reads \(LeadCrew.stateLabel(open, now: now)) in the crew") }
            asked["display"] = nil
            asked["attention"] = nil
            let older = try JSONDecoder().decode(SessionState.self, from: JSONSerialization.data(withJSONObject: asked))
            if LeadCrew.stateLabel(older, now: now) != "Needs you" { failures.append("an older daemon's ask reads \(LeadCrew.stateLabel(older, now: now)) in the crew") }
        }
        var lifted = base
        lifted["usageLimit"] = ["resetsAt": "2026-11-03T11:30:00Z"]
        lifted["display"] = ["kind": "limited", "label": "Usage limit", "resetsAt": "2026-11-03T11:30:00Z"]
        let liftedRow = try JSONDecoder().decode(SessionState.self, from: JSONSerialization.data(withJSONObject: lifted))
        if SessionDisplayKind.of(liftedRow, now: now) != .idle { failures.append("a daemon usage limit past its reset still says \(SessionDisplayKind.of(liftedRow, now: now).rawValue)") }
        guard failures.isEmpty else {
            failures.forEach { print($0) }
            exit(1)
        }
        print("ok   session_display_vectors_test")
    }
}
