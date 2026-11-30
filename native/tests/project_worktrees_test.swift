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
        let merged = session("m", work: with(work) { $0.settledReason = "merged" })
        let listed = [merged, session("s1", work: work), session("m", work: removed), session("gone", work: removed), session("live", work: active), session("none", work: nil)]
        check(ProjectWorktrees.rows(listed).map(\.id) == ["m", "s1"], "rows are settled worktrees on disk, each session once: \(ProjectWorktrees.rows(listed).map(\.id))")
        check(ProjectWorktrees.rows([session("s1", work: work)], answers: ["s1": session("s1", work: removed)]).isEmpty, "a removal the daemon answered drops the row")

        check(ProjectWorktrees.requests("p") == [ScopeRequest(scope: "all", projectID: "p", worktree: "settled"), ScopeRequest(scope: "archived", projectID: "p", worktree: "settled")], "the page reads the project's settled worktrees in open and archived sessions")
        check(ProjectWorktrees.title(2) == "Worktrees · 2", "the section is titled Worktrees with its count")
        check(ProjectWorktrees.outcome(removed) == "Removed ah/fix.", "a removal names the branch")
        check(ProjectWorktrees.outcome(with(work) { $0.branch = ""; $0.cleanup = "removed" }) == "Removed /repo/.worktrees/fix.", "a removal without a branch names the path")
        check(ProjectWorktrees.outcome(work) == "Kept: It holds ignored files outside build and package folders.", "a refusal says the daemon's reason")
        check(ProjectWorktrees.outcome(nil) == "Kept.", "a reply without a worktree says kept")

        let shelf = WorktreeShelf()
        var reloads = 0
        await shelf.clean(decoded, removeIgnored: [], post: { _, _ in removed }, reload: { reloads += 1 })
        check(reloads == 0 && shelf.notice.text == nil, "nothing is cleaned before a project is shown")

        await shelf.load("A") { WorktreeListing(rows: [decoded]) }
        check(shelf.key == "A" && shelf.rows.map(\.id) == ["s1"] && shelf.shown, "a project's read fills its rows")

        await shelf.clean(decoded, removeIgnored: [], post: { _, _ in throw AgenthailAPIError.unavailable("cleaning a worktree is the person's call") }, reload: { reloads += 1 })
        check(shelf.failure == WorktreeShelf.Failure(sessionID: "s1", message: "cleaning a worktree is the person's call") && reloads == 0, "a refused request shows the daemon's message on that row and reads nothing")
        check(shelf.cleaning == nil, "a refused request frees the buttons")

        var sent: [String] = []
        shelf.confirming = "s1"
        let dirty = with(work) { $0.cleanupReason = "dirty"; $0.keptPaths = nil; $0.hint = WorkState.Hint(reason: "It has changes that are not committed.") }
        await shelf.clean(decoded, removeIgnored: [".env.local", "notes/todo.txt"], post: { _, paths in sent = paths; return dirty }, reload: { reloads += 1 })
        check(sent == [".env.local", "notes/todo.txt"], "Remove anyway sends exactly the listed paths")
        check(shelf.failure == nil && shelf.confirming == nil && reloads == 1, "an answered request clears the confirm and reads again")
        check(shelf.rows.first?.worktree?.cleanupReason == "dirty" && WorktreeOffer(shelf.rows[0].worktree!) == .check, "the row shows the daemon's new reason at once")
        check(shelf.notice.text == "Kept: It has changes that are not committed.", "the notice says why it was kept")
        check(shelf.notice(for: "s1") == shelf.notice.text && shelf.notice(for: "other") == nil && shelf.sectionNotice == nil, "a kept notice sits under the row it is about, not at the end of the section")

        let older = Gate()
        let olderRead = Task { await shelf.load("A") { await older.wait(); return WorktreeListing(rows: [decoded]) } }
        await older.started()
        await shelf.clean(decoded, removeIgnored: [], post: { _, _ in removed }, reload: {})
        older.open()
        await olderRead.value
        check(shelf.rows.isEmpty, "a read that started before a removal was answered does not bring the row back")
        check(shelf.sectionNotice == "Removed ah/fix.", "a removal's notice shows at the end of the section once its row is gone")
        await shelf.load("A") { WorktreeListing(failure: "down") }
        check(shelf.rows.isEmpty && shelf.loadFailure == "down" && shelf.shown, "a failed read after a removal keeps the row gone and says the read failed")
        await shelf.load("A") { WorktreeListing(rows: [session("s1", work: dirty)]) }
        check(shelf.rows.first?.worktree?.cleanupReason == "dirty" && shelf.loadFailure == nil, "a read that started after the answer is what the row shows")

        let missing = Gate()
        let missingRead = Task { await shelf.load("A") { await missing.wait(); return WorktreeListing() } }
        await missing.started()
        await shelf.clean(decoded, removeIgnored: [], post: { _, _ in dirty }, reload: {})
        missing.open()
        await missingRead.value
        check(shelf.rows.map(\.id) == ["s1"] && shelf.rows.first?.worktree?.cleanupReason == "dirty", "a kept answer stays on screen when a read that started before it has no row for it")
        await shelf.load("A") { WorktreeListing() }
        check(shelf.rows.isEmpty, "a read that started after the answer and has no row for it drops the row")

        let followed = WorktreeShelf(rereadDelay: .milliseconds(20))
        var rereads = 0
        followed.sourceChanged()
        await followed.load("F") { WorktreeListing(rows: [decoded]) }
        followed.follow { _ in rereads += 1 }
        followed.sourceChanged()
        followed.sourceChanged()
        try? await Task.sleep(for: .milliseconds(300))
        check(rereads == 1, "changes to the catalog read the worktrees again, once for a burst: \(rereads)")
        await followed.load("G") { WorktreeListing() }
        followed.sourceChanged()
        try? await Task.sleep(for: .milliseconds(300))
        check(rereads == 2, "the next project follows the catalog too: \(rereads)")
        weak var released: WorktreeShelf?
        do {
            let shelf = WorktreeShelf(rereadDelay: .milliseconds(20))
            await shelf.load("H") { WorktreeListing() }
            shelf.follow { shelf in await shelf.load("H") { WorktreeListing() } }
            released = shelf
        }
        check(released == nil, "a followed shelf is freed once its screen lets go of it")

        let late = Gate()
        let lateRead = Task { await shelf.load("A") { await late.wait(); return WorktreeListing(rows: [decoded]) } }
        await late.started()
        shelf.confirming = "s1"
        await shelf.load("B") { WorktreeListing(failure: ProjectWorktrees.loadFailure("offline")) }
        check(shelf.notice.text == nil, "switching project drops the last project's notice")
        check(shelf.key == "B" && shelf.rows.isEmpty && shelf.confirming == nil && shelf.loadFailure == "Worktrees didn't load: offline", "another project shows none of the last project's rows, even when its read fails")
        late.open()
        await lateRead.value
        check(shelf.key == "B" && shelf.rows.isEmpty, "a late read for the last project does not fill the new one")

        await shelf.load("B") { WorktreeListing(rows: [session("b1", work: work), session("b3", work: work)]) }
        await shelf.clean(session("b1", work: work), removeIgnored: [], post: { _, _ in dirty }, reload: {})
        await shelf.clean(session("b3", work: work), removeIgnored: [], post: { _, _ in dirty }, reload: {})
        check(shelf.notice(for: "b3") != nil && shelf.notice(for: "b1") == nil, "a later answer moves the notice to its own row")
        await shelf.load("B") { WorktreeListing(rows: [session("b1", work: work)]) }
        await shelf.load("B") { WorktreeListing(failure: "down") }
        check(shelf.rows.map(\.id) == ["b1"] && shelf.loadFailure == "down", "a failed read keeps the rows it had and says so")
        await shelf.load("B") { WorktreeListing(rows: [session("b2", work: work)], failure: "peer: down") }
        check(shelf.rows.map(\.id) == ["b2"] && shelf.loadFailure == "peer: down", "a read that failed on one computer shows the others' rows and names the failure")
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

    @MainActor
    final class Gate {
        private var waiting: CheckedContinuation<Void, Never>?
        private var opened = false

        func wait() async {
            if opened { return }
            await withCheckedContinuation { waiting = $0 }
        }

        func started() async {
            while waiting == nil { await Task.yield() }
        }

        func open() {
            opened = true
            waiting?.resume()
            waiting = nil
        }
    }

    static func check(_ condition: Bool, _ message: String) {
        guard condition else {
            print("FAIL: \(message)")
            exit(1)
        }
    }
}
