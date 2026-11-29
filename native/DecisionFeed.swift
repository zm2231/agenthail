import Foundation
import Observation

@MainActor
@Observable
final class DecisionFeed {
    private(set) var inbox = DecisionInbox()
    private(set) var loaded = false
    private(set) var replies: [String: String] = [:]
    private(set) var dismissing: Set<String> = []
    private(set) var dismissFailures: [String: String] = [:]
    @ObservationIgnored private let load: () async -> DecisionInbox
    @ObservationIgnored private let key: () -> String
    @ObservationIgnored private var shownKey: String?
    @ObservationIgnored private var loadingKey: String?
    @ObservationIgnored private var again = false
    @ObservationIgnored private var dropped = false
    @ObservationIgnored private var fetched = DecisionInbox()
    @ObservationIgnored private var answered: Set<String> = []
    @ObservationIgnored private var started = 0
    @ObservationIgnored private var heldUntil: [String: Int] = [:]
    @ObservationIgnored private(set) var running: Task<Void, Never>?

    init(key: @escaping () -> String, load: @escaping () async -> DecisionInbox) {
        self.key = key
        self.load = load
    }

    var count: Int { inbox.decisions.count }

    func refresh() {
        let wanted = key()
        if shownKey == wanted { return }
        if let loadingKey {
            if loadingKey != wanted { again = true }
            return
        }
        loadingKey = wanted
        again = false
        started += 1
        let number = started
        running = Task { await run(wanted, number: number) }
    }

    func reload() {
        shownKey = nil
        if loadingKey != nil { again = true } else { refresh() }
    }

    private func run(_ wanted: String, number: Int) async {
        let next = await load()
        loadingKey = nil
        let current = !again && key() == wanted
        if current || dropped {
            fetched = next
            answered.formIntersection(next.decisions.flatMap { item in item.openRequests.map { Self.mark(item.sessionId, $0) } })
            let shown = Set(next.decisions.map(\.id))
            replies = replies.filter { shown.contains($0.key) }
            release(through: number)
            publish()
            loaded = true
            shownKey = current ? wanted : nil
            dropped = false
        } else {
            dropped = true
        }
        if again || key() != wanted {
            again = false
            refresh()
        }
    }

    func answered(_ request: SessionRequest, in sessionID: String) {
        answered.insert(Self.mark(sessionID, request))
        publish()
        shownKey = nil
    }

    func startDismissing(_ decisionID: String) -> Bool {
        guard dismissing.insert(decisionID).inserted else { return false }
        dismissFailures[decisionID] = nil
        return true
    }

    func finishDismissing(_ decisionID: String, failure: String?) {
        dismissing.remove(decisionID)
        dismissFailures[decisionID] = failure
    }

    func finishAfterReload(_ decisionID: String, failure: String?) {
        dismissFailures[decisionID] = failure
        heldUntil[decisionID] = started + 1
        reload()
    }

    private func release(through number: Int) {
        let done = heldUntil.filter { $0.value <= number }.map { $0.key }
        for id in done {
            heldUntil[id] = nil
            dismissing.remove(id)
        }
    }

    func replied(_ decisionID: String, to name: String) {
        replies[decisionID] = name
    }

    private static func mark(_ sessionID: String, _ request: SessionRequest) -> String { sessionID + "\u{1}" + request.id }

    private func publish() {
        var shown = fetched
        shown.decisions = fetched.decisions.compactMap { item in
            guard let requests = item.requests, !requests.isEmpty else { return item }
            var item = item
            item.requests = requests.filter { !answered.contains(Self.mark(item.sessionId, $0)) }
            return item.requests!.isEmpty ? nil : item
        }
        if shown != inbox { inbox = shown }
    }
}
