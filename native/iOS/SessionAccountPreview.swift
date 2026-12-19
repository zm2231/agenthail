#if DEBUG
import Foundation

enum SessionAccountPreview {
    nonisolated static var enabled: Bool { ProcessInfo.processInfo.arguments.contains("--preview-session-account") }
    nonisolated(unsafe) private static var pick = ""

    nonisolated static func settingsJSON() -> String {
        let current: String
        switch pick {
        case "": current = #"{"account":"claude-team.json","label":"team@example.com","prefix":"team","source":"project"}"#
        case "auto": current = #"{"source":"session"}"#
        default: current = #"{"account":"\#(pick)","label":"\#(label(pick))","prefix":"p","source":"session"}"#
        }
        return #"{"sessionId":"demo","surface":"claude","account":{"provider":"claude","proxy":"office","current":\#(current),"project":{"account":"claude-team.json","label":"team@example.com","prefix":"team","source":"project"},"options":[{"account":"claude-team.json","label":"team@example.com","room":true},{"account":"claude-spare.json","label":"spare@example.com","room":false}]}}"#
    }

    nonisolated static func act(_ action: [String: Any]) -> (status: Int, body: String) {
        guard action["action"] as? String == "session-account", let account = action["account"] as? String else {
            return (400, #"{"error":{"message":"Not an account change."}}"#)
        }
        pick = account
        return (200, #"{"ok":true,"result":{"evidence":"submitted"}}"#)
    }

    private nonisolated static func label(_ account: String) -> String {
        account == "claude-spare.json" ? "spare@example.com" : "team@example.com"
    }
}
#endif
