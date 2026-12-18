import Foundation

extension AgenthailIOSModel {
    private func inboxHosts() throws -> [InboxPage.Host] {
        let direct = hostOrder.compactMap { connections[$0] }.filter(\.shownReachable).map { InboxPage.Host(id: $0.id, name: $0.name, api: $0.api) }
        let remote = catalog.hosts.compactMap { host -> InboxPage.Host? in
            guard let target = catalog.target(forHost: host.id), let peer = target.remote, let connection = connections[target.hostID] else { return nil }
            return InboxPage.Host(id: host.id, name: host.name, api: connection.api, remote: peer)
        }
        let hosts = direct + remote
        guard !hosts.isEmpty else { throw AgenthailAPIError.unavailable("Connect to your computer first.") }
        return hosts
    }

    func inboxPage(before cursors: [String: Int64]? = nil, partial: (@MainActor (InboxPage) -> Void)? = nil) async throws -> InboxPage {
        try await InboxPage.load(from: inboxHosts(), before: cursors, partial: partial)
    }

    func loadDecisions() async -> DecisionInbox {
        guard let hosts = try? inboxHosts() else { return DecisionInbox() }
        var inbox = await DecisionInbox.load(from: hosts)
        let older = hostOrder.compactMap { connections[$0] }.filter { $0.snapshot != nil && $0.snapshot?.decisionsRev == nil }.map(\.name)
        inbox.outdated = Array(Set(inbox.outdated + older)).sorted()
        return inbox
    }

    func waitDecision(of sessionID: String) -> DecisionItem? {
        shownDecisions.decisions.first { $0.sessionId == sessionID && ($0.kind == "turn" || $0.group == .stopped && $0.workItem == nil) }
    }

    func dismissWait(_ item: DecisionItem) async {
        if let failure = await dismissDecision(item) { operationError = failure }
    }

    func commentDecision(_ item: DecisionItem, requestID: String, text: String, quote: String, view: DecisionViewPin?) async -> String? {
        do {
            let (api, route) = try resolve(item.sessionId)
            try await api.commentDecision(sessionID: route.sessionID, requestID: requestID, text: text, quote: quote, view: view)
        } catch {
            return AgenthailAPIError.userMessage(error)
        }
        decisionFeed.reload()
        return nil
    }

    func decisionViewPage(_ item: DecisionItem, view: DecisionBasis.View) async throws -> String {
        let (api, route) = try resolve(item.sessionId)
        return try await api.sessionViewPage(sessionID: DecisionInbox.viewSession(view.sessionId, routedAs: route.sessionID), name: view.name, version: view.version)
    }

    func dismissDecision(_ item: DecisionItem, reason: String? = nil) async -> String? {
        guard decisionFeed.startDismissing(item.id) else { return nil }
        var failure: String?
        do {
            for dismissal in DecisionInbox.dismissals(of: item) {
                do {
                    if dismissal.workItem != nil, let reporter = try inboxHosts().first(where: { $0.id == dismissal.host }) {
                        try await reporter.api.dismissDecision(sessionID: DecisionInbox.localised(item.sessionId, own: reporter.id), workItem: dismissal.workItem, requestID: nil, host: reporter.remote ?? "")
                    } else {
                        let (api, route) = try resolve(item.sessionId)
                        try await api.dismissDecision(sessionID: route.sessionID, workItem: dismissal.workItem, requestID: dismissal.requestID, reason: reason)
                    }
                } catch where DecisionInbox.settled(error) {}
            }
        } catch {
            failure = AgenthailAPIError.userMessage(error)
        }
        decisionFeed.finishDismissing(item.id, failure: failure)
        decisionFeed.reload()
        await refreshSession(item.sessionId)
        return failure
    }

    func reviewWork(_ item: DecisionItem, workItems: [String], verdict: ReviewVerdict, read: [WorkReview], note: String? = nil) async -> String? {
        guard let ledgerKey = item.ledgerKey, decisionFeed.startDismissing(item.id) else { return nil }
        var failure: String?
        do {
            guard let reporter = try inboxHosts().first(where: { $0.id == (item.hostID ?? "") }) else { throw AgenthailAPIError.unavailable("That computer isn't connected.") }
            try await reporter.api.workReview(ledgerKey: ledgerKey, workItems: workItems, verdict: verdict, submits: WorkReview.submits(read, workItems: workItems, verdict: verdict), note: note, host: reporter.remote)
        } catch {
            failure = AgenthailAPIError.userMessage(error)
        }
        decisionFeed.finishAfterReload(item.id, failure: failure)
        return failure
    }

    func replyToParked(_ item: DecisionItem, words: String) async -> String? {
        do {
            let (api, route) = try resolve(item.sessionId)
            let wire = try api.instructionWire(sessionID: route.sessionID, message: DecisionInbox.reply(words, for: item), author: "person", attachments: [], idempotencyKey: UUID().uuidString)
            _ = try await api.send(wire)
            decisionFeed.replied(item.id, to: sessionName(item.sessionId))
            await refreshSession(item.sessionId)
            return nil
        } catch {
            return AgenthailAPIError.userMessage(error)
        }
    }
}
