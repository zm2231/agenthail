@testable import AgenthailHelpers
import Foundation

@main
struct QueueFactsTest {
    static func main() {
        let caps = Capabilities()
        func queue(_ id: Int64, status: String, evidence: String = "queued", lastError: String? = nil, session: String = "s1", heldBy: String? = nil, historical: Bool? = nil) -> QueueState {
            var fields: [String: Any] = ["id": id, "sessionId": session, "target": "@builder", "message": "check the build", "status": status, "attempts": 1, "queuedAt": "2026-10-18T06:00:00.000000000Z", "evidence": evidence]
            if let lastError { fields["lastError"] = lastError }
            if let heldBy { fields["heldBy"] = heldBy }
            if let historical { fields["historical"] = historical }
            return try! JSONDecoder().decode(QueueState.self, from: JSONSerialization.data(withJSONObject: fields))
        }
        func session(_ id: String, surface: String = "claude", status: String = "idle", readOnly: Bool? = nil, reason: String? = nil, transport: String? = nil) -> SessionState {
            var value = SessionState(id: id, surface: surface, name: id, alias: nil, status: status, lastActive: nil, queueCount: 0, open: true, current: false, currentReason: nil, capabilities: caps, readOnly: readOnly, readOnlyReason: reason)
            value.transport = transport
            return value
        }
        let pending = queue(1, status: "pending")
        let dead = queue(7, status: "dead", evidence: "failed", lastError: "delivery rejected [authentication needed]: 401")
        let canceled = queue(9, status: "canceled", evidence: "canceled")

        expect(QueueFacts.canCancel(pending), "pending offers Cancel")
        expect(!QueueFacts.canCancel(dead), "a dead message is answered through its ask, not canceled")
        expect(!QueueFacts.canCancel(canceled), "canceled offers nothing")

        expect(QueueFacts.reason(queue(1, status: "pending", heldBy: "busy"), target: session("s1", status: "busy")) == "Held: this agent is working", "a busy target holds the message")
        var asking = session("s1", status: "busy")
        asking.attention = RowAttention(kind: "request", reason: "Answer in Agenthail")
        expect(QueueFacts.reason(queue(1, status: "pending", heldBy: "waiting"), target: asking) == "Held: this agent is waiting on you", "a target waiting on its user holds the message")
        var leadHeld = session("s1", status: "busy")
        leadHeld.heldByName = "@lead"
        expect(QueueFacts.reason(queue(1, status: "pending", heldBy: "waiting"), target: leadHeld) == "Held: this agent is waiting on @lead", "a target whose lead holds its wait names the lead")
        expect(QueueFacts.reason(queue(1, status: "pending", heldBy: "waiting"), target: nil) == "Held: this agent is waiting on an answer", "a target the app cannot see names no one")
        expect(QueueFacts.reason(queue(1, status: "pending", heldBy: "offline"), target: nil) == "Held: this agent is offline", "an offline target holds the message")
        expect(QueueFacts.reason(queue(1, status: "pending", heldBy: "retrying"), target: session("s1")) == "Held: waiting to retry", "a refused attempt waits to retry")
        expect(QueueFacts.reason(pending, target: session("s1")) == "Delivers on the next scan", "nothing holds an unheld message")
        expect(pending.queuedDate == Date(timeIntervalSince1970: 1_792_303_200), "queuedAt parses as UTC")
        expect(QueueFacts.reason(pending, target: session("s1", readOnly: true, reason: "Closed in Claude")) == "Closed in Claude", "read-only target gives its reason")
        expect(QueueFacts.reason(pending, target: session("s1", readOnly: true)) == "Target is not writable", "read-only target without a reason")
        expect(QueueFacts.reason(pending, target: session("s1", surface: "codex", status: "notLoaded", transport: "desktop")) == "Loading this Codex conversation before delivery", "desktop Codex loads first")
        expect(QueueFacts.reason(pending, target: session("s1", surface: "codex", status: "notLoaded")) == "Codex conversation is not available to load", "unloadable Codex")
        expect(QueueFacts.reason(queue(1, status: "pending", heldBy: "hostUnreachable"), target: session("s1", surface: "codex", status: "notLoaded")) == "Held: this agent's host is unreachable", "a send the paired host never received names the host")
        expect(QueueFacts.reason(queue(2, status: "pending", evidence: "transport_accepted"), target: nil) == "Transport accepted; receiver completion is pending", "transport accepted evidence wins")
        expect(QueueFacts.reason(queue(3, status: "dead", evidence: "unknown"), target: nil) == "Submitted", "a live unknown outcome reads as submitted")
        expect(QueueFacts.reason(queue(3, status: "dead", evidence: "unknown", historical: true), target: nil) == "Delivery was never confirmed", "a historical unknown outcome was never confirmed")
        expect(queue(4, status: "inflight", evidence: "unknown", historical: false).outcomeLabel == "Submitted", "a live unknown in flight leads with the receipt")
        expect(queue(5, status: "dead", evidence: "unknown", historical: false).outcomeLabel == "Submitted", "a live unknown awaiting review leads with the receipt")
        expect(queue(6, status: "dead", evidence: "unknown", historical: true).outcomeLabel == "Never confirmed", "a historical unknown leads with never confirmed")
        expect(queue(7, status: "dead", evidence: "failed", historical: true).outcomeLabel == "Delivery failed", "a historical failure")
        expect(queue(8, status: "inflight").outcomeLabel == "Sending" && queue(9, status: "dead", evidence: "failed").outcomeLabel == "Delivery needs review", "other rows lead with their status")
        expect(QueueFacts.reason(dead, target: nil) == "Delivery failed", "failed evidence")
        expect(QueueFacts.reason(canceled, target: nil) == "Canceled", "non-pending status uses its label")

        expect(QueueFacts.statusLabel("dead") == "Needs a decision" && QueueFacts.statusLabel("pending") == "Waiting", "status labels are by real status")
        expect(QueueFacts.lastError(queue(4, status: "dead", lastError: "  ")) == nil, "blank last error is hidden")

        expect(QueueFacts.detail(dead, target: nil) == ["Delivery failed", "delivery rejected [authentication needed]: 401"], "a dead item shows its reason and last error")
        expect(QueueFacts.detail(queue(1, status: "pending", heldBy: "busy"), target: session("s1", status: "busy")) == ["Held: this agent is working"], "a held item shows its hold reason")
        expect(QueueFacts.reason(queue(2, status: "pending", heldBy: "behind"), target: session("s1")) == "Held: behind an earlier message", "a message behind an earlier one says so")
        expect(QueueFacts.summary(queue(1, status: "pending", heldBy: "waiting"), target: session("s1", status: "busy"), age: "5m") == "Held: this agent is waiting on you · Queued 5m", "the conversation dock shows the hold reason and age")
        let attached = try! JSONDecoder().decode(QueueState.self, from: Data(#"{"id":3,"sessionId":"s1","target":"@builder","message":"see these","status":"pending","attempts":0,"queuedAt":"2026-10-18T06:00:00Z","evidence":"queued","attachments":[{"id":"a","name":"shot.png","mediaType":"image/png","bytes":3,"width":1,"height":1},{"id":"b","name":"log.txt","mediaType":"text/plain","bytes":4}]}"#.utf8))
        expect(QueueFacts.attachmentNames(attached) == "shot.png, log.txt" && attached.hasAttachments, "a queued message names its attachments")
        expect(QueueFacts.attachmentNames(queue(1, status: "pending")) == nil, "a queued message without attachments names none")
        func steerCaps(_ images: Bool?) -> Capabilities {
            var capabilities = Capabilities(steer: true)
            capabilities.steerImages = images
            return capabilities
        }
        func row(_ fields: String) -> QueueState {
            try! JSONDecoder().decode(QueueState.self, from: Data(#"{"id":3,"sessionId":"s1","target":"@builder","message":"see these","status":"pending","attempts":0,"queuedAt":"2026-10-18T06:00:00Z","evidence":"queued"\#(fields)}"#.utf8))
        }
        expect(QueueSteer.refusal(row(#","author":"""#), capabilities: steerCaps(true))?.contains("another session") == true, "a row another session sent can't steer as the person")
        expect(QueueSteer.refusal(row(#","author":"person","attachments":[{"id":"a","name":"shot.png","mediaType":"image/png","bytes":3}]"#), capabilities: steerCaps(true)) == nil, "the person's own row steers")
        let fileOnly = row(#","attachments":[{"id":"b","name":"log.txt","mediaType":"text/plain","bytes":4}]"#)
        expect(QueueSteer.refusal(queue(1, status: "pending"), capabilities: steerCaps(nil)) == nil, "a text row steers on any computer")
        expect(QueueSteer.refusal(attached, capabilities: steerCaps(true)) == nil, "an image steers where the session's steer takes images")
        expect(QueueSteer.refusal(attached, capabilities: steerCaps(false))?.contains("images can't join") == true, "an image waits where the steer takes none")
        expect(QueueSteer.refusal(fileOnly, capabilities: steerCaps(false)) == nil, "a file steers as its path even where images can't")
        expect(QueueSteer.refusal(fileOnly, capabilities: steerCaps(nil))?.contains("Update Agenthail") == true, "an older computer's attachments wait")
        expect(QueueSteer.refusal(row(#","serviceTier":"fast""#), capabilities: steerCaps(true))?.contains("turn settings") == true, "steer can't carry turn settings")
        expect(QueueSteer.refusal(row(#","model":"m""#), capabilities: steerCaps(true))?.contains("model") == true, "steer can't carry a model")
        expect(QueueSteer.refusal(row(#","attachments":[{"id":"b","name":"log.txt","mediaType":"text/plain","bytes":4,"missing":true}]"#), capabilities: steerCaps(true))?.contains("gone") == true, "a row whose file is gone can't steer")
        expect(queue(1, status: "pending", heldBy: "waiting").queuedReceipt(waitsOn: "you") == "Queued for @builder, which is waiting on you; sends after you answer.", "a refreshed receipt keeps that the target is waiting on you")
        expect(queue(1, status: "pending", heldBy: "waiting").queuedReceipt(waitsOn: "@lead") == "Queued for @builder, which is waiting on @lead; sends after it's answered.", "a refreshed receipt for a wait its lead holds names the lead")
        expect(queue(1, status: "pending", heldBy: "waiting").queuedReceipt(waitsOn: SessionState.unknownHolder) == "Queued for @builder, which is waiting on an answer; sends after it's answered.", "a target the app cannot see names no one")
        expect(queue(1, status: "pending", heldBy: "waiting").holdLabel(waitsOn: "@lead") == "Held: this agent is waiting on @lead", "a message held behind a lead's wait names the lead")
        expect(queue(1, status: "pending", heldBy: "busy").queuedReceipt(waitsOn: "you") == "Queued for @builder; sends when current turn ends.", "a refreshed receipt for a busy target sends after the turn")
        expect(QueueFacts.undelivered([pending, dead, queue(5, status: "delivered"), queue(6, status: "pending", session: "s2")], for: "s1").map(\.id) == [1, 7], "undelivered keeps this session's non-delivered items")

        let decoded = try! JSONDecoder().decode(SessionState.self, from: Data(#"{"id":"s1","surface":"codex","name":"n","status":"notLoaded","queueCount":0,"open":false,"current":false,"capabilities":{"send":true,"stream":true,"reply":true,"goal":false,"compact":false,"model":true,"interrupt":true,"steer":true},"transport":"desktop"}"#.utf8))
        expect(decoded.transport == "desktop", "session transport decodes from the snapshot")
        print("queue facts tests passed")
    }

    static func expect(_ condition: Bool, _ message: String) {
        if !condition {
            FileHandle.standardError.write(Data("FAIL: \(message)\n".utf8))
            exit(1)
        }
    }
}
