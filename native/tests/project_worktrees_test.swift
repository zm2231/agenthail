@testable import AgenthailHelpers
import Foundation

@main
struct ProjectWorktreesTest {
    @MainActor
    static func main() async {
        let json = #"""
        {"id":"s1","surface":"claude","name":"fix","status":"idle","queueCount":0,"open":false,"current":false,"archived":true,
         "capabilities":{"send":true,"stream":true,"reply":true,"goal":false,"compact":false,"model":false,"interrupt":false,"steer":false},
         "worktree":{"path":"/repo/.worktrees/fix","branch":"ah/fix","base":"main","state":"settled","settledReason":"person","cleanup":"kept","cleanupReason":"ignored","keptPaths":[".env.local","notes/todo.txt"],
                     "hint":{"reason":"It holds ignored files outside build and package folders.","command":"git -C /repo/.worktrees/fix status --ignored"}}}
        """#
        guard let decoded = try? JSONDecoder().decode(SessionState.self, from: Data(json.utf8)), let work = decoded.worktree else {
            check(false, "a session row with a worktree decodes")
            return
        }
        check(work.branch == "ah/fix" && work.keptPaths == [".env.local", "notes/todo.txt"] && work.hint?.command?.hasSuffix("status --ignored") == true, "the worktree's branch, kept paths and hint decode")
        check(work.onDisk, "a kept settled worktree is on disk whatever its settled reason")
        check(WorktreeOffer(work) == .removeAnyway([".env.local", "notes/todo.txt"]), "ignored files with paths offer Remove anyway with those paths")

        check(WorktreeOffer(with(work) { $0.cleanup = "pending"; $0.cleanupReason = nil }) == .remove, "work not yet kept offers Remove")
        check(WorktreeOffer(with(work) { $0.cleanupReason = "open" }) == .remove, "work kept only while a session has it open offers Remove")
        check(WorktreeOffer(with(work) { $0.cleanupReason = "project" }) == .remove, "work kept as an added project offers Remove")
        check(WorktreeOffer(with(work) { $0.cleanupReason = "dirty" }) == .check, "uncommitted changes offer Check again")
        check(WorktreeOffer(with(work) { $0.keptPaths = nil }) == .check, "ignored files without a list offer Check again")
        check(WorktreeOffer.confirmation(["a"]).contains("this ignored file") && WorktreeOffer.confirmation(["a", "b"]).contains("these 2 ignored files"), "the confirmation counts the files it deletes")

        let removed = with(work) { $0.cleanup = "removed" }
        let active = WorkState(path: work.path, branch: work.branch, state: "active")
        let member = session("m", work: with(work) { $0.settledReason = "merged" })
        let listed = [session("s1", work: work), session("m", work: removed), session("gone", work: removed), session("live", work: active), session("none", work: nil)]
        let rows = ProjectWorktrees.rows(members: [member], listed: listed)
        check(rows.map(\.id) == ["m", "s1"], "rows are settled worktrees on disk, members first and each session once: \(rows.map(\.id))")
        check(ProjectWorktrees.rows(members: [], listed: [session("s1", work: work)], answers: ["s1": removed]).isEmpty, "a removal the daemon answered drops the row before the next read")

        check(ProjectWorktrees.request("p") == ScopeRequest(scope: "archived", projectID: "p", worktree: "settled"), "the page reads the project's archived settled worktrees")
        check(ProjectWorktrees.title(2) == "Worktrees · 2", "the section is titled Worktrees with its count")
        check(ProjectWorktrees.outcome(removed) == "Removed ah/fix.", "a removal names the branch")
        check(ProjectWorktrees.outcome(with(work) { $0.branch = "" ; $0.cleanup = "removed" }) == "Removed /repo/.worktrees/fix.", "a removal without a branch names the path")
        check(ProjectWorktrees.outcome(work) == "Kept: It holds ignored files outside build and package folders.", "a refusal says the daemon's reason")
        check(ProjectWorktrees.outcome(nil) == "Kept.", "a reply without a worktree says kept")

        let shelf = WorktreeShelf()
        var reloads = 0
        await shelf.clean(decoded, removeIgnored: [], post: { _, _ in throw AgenthailAPIError.unavailable("cleaning a worktree is the person's call") }, reload: { reloads += 1 })
        check(shelf.failure == WorktreeShelf.Failure(sessionID: "s1", message: "cleaning a worktree is the person's call") && reloads == 0, "a refused request shows the daemon's message on that row and reads nothing")
        check(shelf.cleaning == nil, "a refused request frees the buttons")

        var sent: [String] = []
        shelf.confirming = "s1"
        await shelf.clean(decoded, removeIgnored: [".env.local", "notes/todo.txt"], post: { _, paths in sent = paths; return with(work) { $0.cleanupReason = "dirty"; $0.keptPaths = nil; $0.hint = WorkState.Hint(reason: "It has changes that are not committed.") } }, reload: { reloads += 1 })
        check(sent == [".env.local", "notes/todo.txt"], "Remove anyway sends exactly the listed paths")
        check(shelf.failure == nil && shelf.confirming == nil && reloads == 1, "an answered request clears the confirm and reads again")
        let answered = shelf.rows(members: [decoded])
        check(answered.first?.worktree?.cleanupReason == "dirty" && WorktreeOffer(answered[0].worktree!) == .check, "the row shows the daemon's new reason at once")
        check(shelf.notice.text == "Kept: It has changes that are not committed.", "the notice says why it was kept")

        await shelf.load { [session("s1", work: work)] }
        check(shelf.answers.isEmpty && shelf.listed.count == 1, "a fresh read replaces the held answers")
        await shelf.load { throw AgenthailAPIError.unavailable("offline") }
        check(shelf.loadFailure == "offline" && shelf.listed.count == 1, "a failed read keeps the rows it had")
        print("ok")
    }

    static func with(_ work: WorkState, _ change: (inout WorkState) -> Void) -> WorkState {
        var work = work
        change(&work)
        return work
    }

    static func session(_ id: String, work: WorkState?) -> SessionState {
        var session = SessionState(id: id, surface: "claude", name: id, alias: nil, status: "idle", lastActive: nil, queueCount: 0, open: false, current: false, currentReason: nil, capabilities: Capabilities(), readOnly: nil, readOnlyReason: nil)
        session.worktree = work
        return session
    }

    static func check(_ condition: Bool, _ message: String) {
        guard condition else {
            print("FAIL: \(message)")
            exit(1)
        }
    }
}
