import Foundation

extension AgenthailIOSModel {
    var inboxStops: InboxStops {
        InboxStops.build(replacements: leadReplacements, inbox: decisionFeed.inbox)
    }

    var shownDecisions: DecisionInbox {
        var inbox = decisionFeed.inbox
        inbox.decisions = inboxStops.decisions
        return inbox
    }

    func sessionName(_ sessionID: String) -> String {
        session(sessionID)?.displayName ?? (DecisionItem.isOutsideEverySession(sessionID) ? "Outside every agent session" : "Unknown session")
    }

    func decisionTitle(_ item: DecisionItem) -> String {
        session(item.sessionId)?.displayName ?? item.sessionName ?? sessionName(item.sessionId)
    }

    func sessionTitle(_ sessionID: String) -> String? { session(sessionID)?.inboxTitle }

    func projectOfSession() -> (String) -> String? {
        let projects = sessionProjects
        return { projects[$0] }
    }
}
