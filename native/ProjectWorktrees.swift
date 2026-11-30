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

    static func request(_ projectID: String) -> ScopeRequest {
        ScopeRequest(scope: "archived", projectID: projectID, worktree: filter)
    }

    static func onDisk(_ session: SessionState) -> Bool { session.worktree?.onDisk == true }

    static func rows(members: [SessionState], listed: [SessionState], answers: [String: WorkState] = [:]) -> [SessionState] {
        var seen: Set<String> = []
        return (members + listed).compactMap { session in
            guard seen.insert(session.id).inserted else { return nil }
            var row = session
            if let answer = answers[session.id] { row.worktree = answer }
            return onDisk(row) ? row : nil
        }
    }

    static func outcome(_ work: WorkState?) -> String {
        guard let work else { return "Kept." }
        if work.cleanup == "removed" { return "Removed \(work.title)." }
        return work.hint.map { "Kept: \($0.reason)" } ?? "Kept."
    }

    static func title(_ count: Int) -> String { "Worktrees · \(count)" }
}

@MainActor
@Observable
final class WorktreeShelf {
    struct Failure: Equatable {
        let sessionID: String
        let message: String
    }

    private(set) var listed: [SessionState] = []
    private(set) var answers: [String: WorkState] = [:]
    private(set) var cleaning: String?
    private(set) var failure: Failure?
    private(set) var loadFailure: String?
    var confirming: String?
    let notice = TransientNotice()

    func rows(members: [SessionState]) -> [SessionState] {
        ProjectWorktrees.rows(members: members, listed: listed, answers: answers)
    }

    func load(_ read: () async throws -> [SessionState]) async {
        do {
            listed = try await read()
            answers = [:]
            loadFailure = nil
        } catch {
            loadFailure = AgenthailAPIError.userMessage(error)
        }
    }

    func clean(_ session: SessionState, removeIgnored: [String], post: (SessionState, [String]) async throws -> WorkState?, reload: () async -> Void) async {
        guard cleaning == nil else { return }
        cleaning = session.id
        failure = nil
        confirming = nil
        defer { cleaning = nil }
        do {
            let work = try await post(session, removeIgnored)
            if let work { answers[session.id] = work }
            notice.show(ProjectWorktrees.outcome(work))
        } catch {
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

    func allPages(_ request: ScopeRequest) async throws -> [SessionState] {
        var rows: [SessionState] = []
        var cursor: String?
        repeat {
            let page = try await scopePage(request, cursor: cursor, limit: 200)
            rows += page.sessions
            cursor = page.nextCursor
        } while cursor != nil
        return rows
    }
}
