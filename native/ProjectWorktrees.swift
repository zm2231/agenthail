import Foundation
import Observation

struct WorkState: Codable, Hashable {
    struct Hint: Codable, Hashable {
        let reason: String
        var command: String? = nil
    }

    let path: String
    var branch: String = ""
    var base: String = ""
    let state: String
    var settledReason: String? = nil
    var cleanup: String? = nil
    var cleanupReason: String? = nil
    var keptPaths: [String]? = nil
    var hint: Hint? = nil

    var onDisk: Bool { state == "settled" && cleanup != "removed" }
    var title: String { branch.isEmpty ? path : branch }
}

enum WorktreeOffer: Equatable {
    case remove
    case check
    case removeAnyway([String])

    init(_ work: WorkState) {
        if work.cleanup != "kept" || work.cleanupReason == "open" || work.cleanupReason == "project" {
            self = .remove
        } else if work.cleanupReason == "ignored", let paths = work.keptPaths, !paths.isEmpty {
            self = .removeAnyway(paths)
        } else {
            self = .check
        }
    }

    static func confirmation(_ paths: [String]) -> String {
        "Remove anyway deletes \(paths.count == 1 ? "this ignored file" : "these \(paths.count) ignored files") with the worktree:"
    }
}

struct WorkCleanReply: Decodable {
    var worktree: WorkState?
}

enum ProjectWorktrees {
    static let filter = "settled"
    static let removeNote = "Remove deletes its folder and branch if nothing in them would be lost."

    static func requests(_ projectID: String) -> [ScopeRequest] {
        ["all", "archived"].map { ScopeRequest(scope: $0, projectID: projectID, worktree: filter) }
    }

    static func onDisk(_ session: SessionState) -> Bool { session.worktree?.onDisk == true }

    static func rows(_ listed: [SessionState], answers: [String: SessionState] = [:]) -> [SessionState] {
        var seen: Set<String> = []
        let answered = answers.values.filter { answer in !listed.contains { $0.id == answer.id } }.sorted { $0.id < $1.id }
        return (listed + answered).compactMap { session in
            guard session.subagent == nil, seen.insert(session.id).inserted else { return nil }
            let row = answers[session.id] ?? session
            return onDisk(row) ? row : nil
        }
    }

    static func outcome(_ work: WorkState?) -> String {
        guard let work else { return "Kept." }
        if work.cleanup == "removed" { return "Removed \(work.title)." }
        return work.hint.map { "Kept: \($0.reason)" } ?? "Kept."
    }

    static func title(_ count: Int) -> String { "Worktrees · \(count)" }

    static func loadFailure(_ message: String) -> String { "Worktrees didn't load: \(message)" }
}

struct WorktreeListing {
    var rows: [SessionState] = []
    var failure: String?
}

@MainActor
@Observable
final class WorktreeShelf {
    struct Failure: Equatable {
        let sessionID: String
        let message: String
    }

    private struct Answer {
        let row: SessionState
        let after: Int
    }

    private(set) var key: String?
    private(set) var listed: [SessionState] = []
    private var answers: [String: Answer] = [:]
    private(set) var cleaning: String?
    private(set) var failure: Failure?
    private(set) var loadFailure: String?
    var confirming: String?
    let notice = TransientNotice()
    private(set) var noticeSessionID: String?
    private var started = 0
    private var applied = 0
    @ObservationIgnored private var reread: (@MainActor (WorktreeShelf) async -> Void)?
    @ObservationIgnored private let rereadDelay: Duration
    @ObservationIgnored private lazy var rereads = Coalescer(delay: rereadDelay) { [weak self] in
        guard let self, let reread else { return }
        await reread(self)
    }

    init(rereadDelay: Duration = .seconds(3)) { self.rereadDelay = rereadDelay }

    var rows: [SessionState] { ProjectWorktrees.rows(listed, answers: answers.mapValues(\.row)) }

    func notice(for sessionID: String) -> String? {
        noticeSessionID == sessionID ? notice.text : nil
    }

    var sectionNotice: String? {
        guard let text = notice.text else { return nil }
        return rows.contains { $0.id == noticeSessionID } ? nil : text
    }

    var shown: Bool { !rows.isEmpty || loadFailure != nil || notice.text != nil }

    func show(_ key: String) {
        guard key != self.key else { return }
        self.key = key
        listed = []
        answers = [:]
        failure = nil
        loadFailure = nil
        confirming = nil
        notice.dismiss()
        rereads.cancel()
        started += 1
        applied = started
    }

    func follow(_ reread: @escaping @MainActor (WorktreeShelf) async -> Void) { self.reread = reread }

    func sourceChanged() {
        guard reread != nil else { return }
        rereads.request()
    }

    func load(_ key: String, _ read: () async -> WorktreeListing) async {
        show(key)
        started += 1
        let mine = started
        let listing = await read()
        guard !Task.isCancelled, self.key == key, mine > applied else { return }
        applied = mine
        if listing.failure == nil || !listing.rows.isEmpty {
            listed = listing.rows
            answers = answers.filter { $0.value.after >= mine }
        }
        loadFailure = listing.failure
    }

    func clean(_ session: SessionState, removeIgnored: [String], post: (SessionState, [String]) async throws -> WorkState?, reload: () async -> Void) async {
        guard cleaning == nil, let key else { return }
        cleaning = session.id
        failure = nil
        confirming = nil
        defer { cleaning = nil }
        do {
            let work = try await post(session, removeIgnored)
            guard self.key == key else { return }
            if let work {
                var row = rows.first { $0.id == session.id } ?? session
                row.worktree = work
                answers[session.id] = Answer(row: row, after: started)
            }
            noticeSessionID = session.id
            notice.show(ProjectWorktrees.outcome(work))
        } catch {
            guard self.key == key else { return }
            failure = Failure(sessionID: session.id, message: AgenthailAPIError.userMessage(error))
            return
        }
        await reload()
    }
}

extension AgenthailAPI {
    func workClean(sessionID: String, removeIgnored: [String], idempotencyKey: String = UUID().uuidString) async throws -> WorkState? {
        var body: [String: Any] = ["action": "work-clean", "sessionId": sessionID]
        if !removeIgnored.isEmpty { body["removeIgnored"] = removeIgnored }
        return try await workCleanReply(body, idempotencyKey: idempotencyKey).worktree
    }

    func projectWorktrees(_ projectID: String) async throws -> [SessionState] {
        var rows: [SessionState] = []
        for request in ProjectWorktrees.requests(projectID) {
            var cursor: String?
            repeat {
                let page = try await scopePage(request, cursor: cursor, limit: 200)
                rows += page.sessions
                cursor = page.nextCursor
            } while cursor != nil
        }
        return rows
    }
}
