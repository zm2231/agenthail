@testable import AgenthailHelpers
import Foundation
import Network
import Observation

@MainActor
final class TimelineRecorder {
    private let pane: SessionPane
    private var watching = true
    private(set) var shown: [[String]] = []

    init(_ pane: SessionPane) {
        self.pane = pane
        shown.append(pane.timelineItems.map(\.id))
        watch()
    }

    func stop() {
        watching = false
    }

    private func watch() {
        withObservationTracking { _ = pane.timelineItems } onChange: { [weak self] in
            Task { @MainActor in
                guard let self, self.watching else { return }
                self.shown.append(self.pane.timelineItems.map(\.id))
                self.watch()
            }
        }
    }
}

@main
struct SessionPaneTest {
    @MainActor
    static func main() async {
        let model = AgenthailModel(connecting: false)
        let first = model.openPane()
        let second = model.openPane()
        first.select("A")
        second.select("A")

        first.composer = "shared draft"
        check(second.composer == "shared draft", "panes on one session share its draft")

        second.select("B")
        check(second.composer.isEmpty, "another session starts with its own draft")
        second.composer = "only B"
        second.select("A")
        check(first.composer == "shared draft" && second.composer == "shared draft", "returning to a session keeps its draft")
        check(model.draft(for: "B").text == "only B", "leaving a session keeps its draft")

        model.draft(for: "A").restore("restored")
        check(first.composer == "shared draft\n\nrestored" && second.composer == first.composer, "restored text reaches every pane on the session")

        model.closePane(second)
        second.select("C")
        check(second.selectedSessionID == "A", "a closed pane ignores selection")
        check(first.selectedSessionID == "A", "closing one pane leaves the others")

        let working = SessionState(id: "W", surface: "codex", name: "w", alias: nil, status: "busy", lastActive: nil, queueCount: 0, open: true, current: true, currentReason: nil, capabilities: Capabilities(), readOnly: nil, readOnlyReason: nil)
        check(SessionPane.stopAvailable(working, removed: false, draftEmpty: true), "an empty draft lets Stop interrupt a working session")
        check(!SessionPane.stopAvailable(working, removed: false, draftEmpty: false), "a draft turns Stop into queue or steer")
        check(!SessionPane.stopAvailable(working, removed: true, draftEmpty: true), "a removed session cannot be stopped")
        let readOnly = SessionState(id: "R", surface: "codex", name: "r", alias: nil, status: "busy", lastActive: nil, queueCount: 0, open: true, current: true, currentReason: nil, capabilities: Capabilities(), readOnly: true, readOnlyReason: nil)
        check(!SessionPane.stopAvailable(readOnly, removed: false, draftEmpty: true), "a read-only session cannot be stopped")
        let idle = SessionState(id: "I", surface: "codex", name: "i", alias: nil, status: "idle", lastActive: nil, queueCount: 0, open: true, current: true, currentReason: nil, capabilities: Capabilities(), readOnly: nil, readOnlyReason: nil)
        check(!SessionPane.stopAvailable(idle, removed: false, draftEmpty: true) && !SessionPane.stopAvailable(nil, removed: false, draftEmpty: true), "nothing to stop when idle or unselected")

        first.composer = "kept"
        first.showProject("P")
        check(first.shownProjectID == "P" && first.selectedSessionID == nil && first.selectedSession == nil && first.displayedSession == nil, "a shown project leaves no session for commands to act on")
        check(model.draft(for: "A").text == "kept", "showing a project keeps the session's draft")
        first.select("A")
        check(first.shownProjectID == nil && first.selectedSessionID == "A" && first.composer == "kept", "selecting a session leaves the project and restores its draft")
        first.showProject("P")
        first.openNewSession()
        check(first.shownProjectID == nil && first.newSession != nil, "New Session leaves the project")

        UserDefaults.standard.removeObject(forKey: "sessionTabs")
        let tabbedModel = AgenthailModel(connecting: false)
        let tabbed = tabbedModel.mainPane!
        tabbed.select("A")
        tabbed.openNewSession()
        let new = SessionTabs.newSession
        check(tabbed.tabs.tabs.map(\.id) == ["A", new] && tabbed.tabs.active == new && tabbed.selectedSessionID == nil && tabbed.newSession != nil, "New Session opens its own tab and clears the selection")
        tabbed.newSession?.form.message = "half written"
        tabbed.activateTab("A")
        check(tabbed.selectedSessionID == "A" && tabbed.newSession?.form.message == "half written", "switching away keeps the New Session draft")
        tabbed.openNewSession()
        check(tabbed.tabs.tabs.count == 2 && tabbed.selectedSessionID == nil, "New Session reuses its open tab")
        tabbed.stepTab(-1)
        tabbed.stepTab(1)
        check(tabbed.selectedSessionID == nil && tabbed.tabs.active == new, "stepping onto the New Session tab shows it")
        tabbed.showStarted("S")
        check(tabbed.tabs.tabs.map(\.id) == ["A", "S"] && tabbed.tabs.active == "S" && tabbed.selectedSessionID == "S" && tabbed.newSession == nil, "a started session takes over the New Session tab")
        let tabReaders = PaneChanges(tabbed) { _ = $0.tabs }
        tabbed.select("S")
        tabbed.activateTab("S")
        check(tabReaders.count == 0 && tabbed.tabs.active == "S", "reselecting the active tab leaves tab readers alone: \(tabReaders.count)")
        tabbed.openNewSession()
        tabbed.activateTab("A")
        check(!tabbed.tabs.tabs.contains { $0.id == new } && tabbed.selectedSessionID == "A", "an empty New Session tab closes when you leave it: \(tabbed.tabs.tabs.map(\.id))")
        tabbed.openNewSession()
        tabbed.newSession?.form.model = "a-model-the-person-picked"
        tabbed.activateTab("A")
        check(tabbed.tabs.tabs.contains { $0.id == new } && tabbed.newSession?.form.model == "a-model-the-person-picked", "a New Session with an option the person picked stays when left, without a message: \(tabbed.tabs.tabs.map(\.id))")
        tabbed.closeTab(new)
        tabbed.openNewSession(host: nil, folder: "/work/chosen-folder")
        tabbed.activateTab("A")
        check(tabbed.tabs.tabs.contains { $0.id == new } && tabbed.newSession?.form.folder == "/work/chosen-folder", "a New Session opened for a project folder stays when left: \(tabbed.tabs.tabs.map(\.id))")
        tabbed.closeTab(new)
        tabbed.select("B")
        tabbed.select("C")
        tabbed.tabCapacity = 2
        check(tabbed.tabs.tabs.map(\.id) == ["B", "C"] && tabbed.closedTab?.id == "A", "a full strip closes the least recently used tabs and offers the last one back: \(tabbed.tabs.tabs.map(\.id)) \(String(describing: tabbed.closedTab))")
        tabbed.reopenClosedTab()
        check(tabbed.tabs.active == "A" && tabbed.tabs.tabs.count == 2 && tabbed.closedTab?.id == "B", "Reopen brings the tab back and the strip stays full: \(tabbed.tabs.tabs.map(\.id))")
        tabbed.select("C")
        check(tabbed.tabs.tabs.count == 2 && tabbed.tabs.active == "C" && tabbed.closedTab?.titles.count == 1, "switching to an open tab closes none: \(tabbed.tabs.tabs.map(\.id))")
        tabbed.tabCapacity = .max
        ["H1", "H2"].forEach {
            tabbedModel.draft(for: $0).text = "held"
            tabbed.select($0)
        }
        tabbed.select("C")
        tabbed.select("A")
        tabbed.tabCapacity = 2
        tabbed.select("C")
        tabbed.select("A")
        tabbed.select("C")
        tabbed.stepTab(1)
        tabbed.activateTab("A")
        check(Set(tabbed.tabs.tabs.map(\.id)) == ["A", "C", "H1", "H2"] && tabbed.tabs.active == "A", "switching between open tabs in a strip held past capacity closes none: \(tabbed.tabs.tabs.map(\.id))")
        tabbed.select("D")
        check(Set(tabbed.tabs.tabs.map(\.id)) == ["A", "D", "H1", "H2"] && tabbed.closedTab?.id == "C", "a new tab in a held strip closes the older open tab, never the one just left: \(tabbed.tabs.tabs.map(\.id)) \(String(describing: tabbed.closedTab))")
        tabbed.tabCapacity = .max
        ["H1", "H2"].forEach {
            tabbedModel.draft(for: $0).text = ""
            tabbed.closeTab($0)
        }
        tabbed.activateTab("A")
        tabbed.closeTab("D")
        func row(_ id: String) -> SessionState {
            SessionState(id: id, surface: "codex", name: id, alias: nil, status: "busy", lastActive: nil, queueCount: 0, open: true, current: true, currentReason: nil, capabilities: Capabilities(), readOnly: nil, readOnlyReason: nil)
        }
        let listed = DashboardSnapshot(updatedAt: "1", eventCursor: nil, hostEpoch: nil, catalogSeq: nil, daemon: DaemonState(running: true, pid: nil, stale: nil, refreshError: nil, host: nil, hosts: nil), surfaces: [], sessions: [row("A"), row("S")], totalSessions: 2, queue: [], channels: [], relays: [], history: [], codexRecentHours: 24, busyDelivery: nil)
        tabbed.activateTab("A")
        tabbed.showProject("P")
        tabbedModel.adopt(listed)
        tabbed.reconcile()
        check(tabbed.shownProjectID == "P" && tabbed.selectedSessionID == nil, "a catalog refresh brought a session back behind the shown project")
        tabbed.closeTab("S")
        check(tabbed.shownProjectID == "P" && tabbed.selectedSessionID == nil, "closing a tab left the shown project")
        tabbed.showStarted("S")
        let startedTabs = try! JSONDecoder().decode(SessionTabs.self, from: JSONEncoder().encode(tabbed.tabs))
        check(startedTabs.tabs.first { $0.id == "S" }?.name == "S", "a started session's tab keeps its name for restoring before the session list arrives: \(startedTabs.tabs)")
        tabbed.showProject("P")
        tabbed.activateTab("A")
        check(tabbed.shownProjectID == nil && tabbed.selectedSessionID == "A", "activating a tab shows its session")
        tabbed.showProject("P")
        tabbed.stepTab(1)
        check(tabbed.shownProjectID == nil && tabbed.selectedSessionID != nil, "stepping to a tab shows its session")
        tabbed.openNewSession()
        tabbed.showProject("P")
        tabbed.showStarted("T")
        check(tabbed.shownProjectID == nil && tabbed.selectedSessionID == "T", "a session that finishes starting while a project is shown is shown, with nothing hidden behind it")
        tabbed.closeTab("T")
        tabbed.closeTab("A")
        tabbed.closeTab("S")
        check(tabbed.tabs.tabs.map(\.id) == [new] && tabbed.selectedSessionID == nil && tabbed.newSession?.form.message == "", "closing the last tab leaves a fresh New Session")
        tabbed.select("A")
        tabbed.select("S")
        tabbed.showInbox()
        check(tabbed.showsInbox && tabbed.selectedSessionID == nil && tabbed.displayedSession == nil && tabbed.tabs.tabs.map(\.id) == ["A", "S"], "the Inbox shows in place of the active tab and keeps the tabs; the empty New Session tab closed when left")
        tabbedModel.adopt(listed)
        tabbed.reconcile()
        check(tabbed.showsInbox && tabbed.selectedSessionID == nil, "a catalog refresh leaves the Inbox shown")
        tabbed.closeTab("S")
        check(tabbed.showsInbox && tabbed.selectedSessionID == nil, "closing the active tab leaves the Inbox shown")
        tabbed.activateTab("A")
        check(!tabbed.showsInbox && tabbed.selectedSessionID == "A", "activating a tab leaves the Inbox")
        tabbed.showInbox()
        tabbed.openNewSession()
        check(!tabbed.showsInbox && tabbed.newSession != nil && tabbed.tabs.active == new && tabbed.selectedSessionID == nil, "New Session leaves the Inbox")
        tabbed.showInbox()
        tabbed.closeTab(new)
        check(tabbed.showsInbox && tabbed.newSession == nil && tabbed.selectedSessionID == nil, "closing the New Session tab while the Inbox shows leaves the Inbox")
        tabbed.showProject("P")
        check(!tabbed.showsInbox && tabbed.shownProjectID == "P", "a project replaces the Inbox")
        tabbed.showInbox()
        check(tabbed.showsInbox && tabbed.shownProjectID == nil, "the Inbox replaces a project")
        tabbed.showAll()
        check(!tabbed.showsInbox && tabbed.selectedSessionID == "A", "All returns to the active tab")
        tabbed.showInbox()
        tabbed.select("S")
        check(!tabbed.showsInbox && tabbed.selectedSessionID == "S", "selecting a session leaves the Inbox")
        UserDefaults.standard.removeObject(forKey: "sessionTabs")

        let plain = model.openPane()
        plain.select("A")
        plain.openNewSession()
        check(plain.selectedSessionID == nil && plain.newSession != nil && plain.tabs.tabs.isEmpty, "without tabs New Session replaces the selection")
        plain.select("B")
        check(plain.newSession == nil && plain.selectedSessionID == "B", "choosing a session leaves New Session")
        plain.showInbox()
        check(plain.showsInbox && plain.selectedSessionID == nil, "without tabs the Inbox replaces the selection")
        plain.select("A")
        check(!plain.showsInbox && plain.selectedSessionID == "A", "without tabs choosing a session leaves the Inbox")
        plain.showInbox()
        plain.openNewSession()
        check(!plain.showsInbox && plain.newSession != nil, "without tabs New Session leaves the Inbox")
        plain.showInbox()
        plain.showAll()
        check(!plain.showsInbox && plain.newSession != nil, "All returns to the New Session the Inbox covered")

        func inProject(_ id: String, _ project: String) -> SessionState {
            var session = row(id)
            session.project = ProjectIdentity(id: project, displayName: project, rootPath: "/work/" + project, kind: "git")
            return session
        }
        let laptop = SessionHost(id: "", name: "laptop", state: "local")
        func catalog(_ projects: [ProjectState]) -> DashboardSnapshot {
            DashboardSnapshot(updatedAt: "2", eventCursor: nil, hostEpoch: nil, catalogSeq: nil, daemon: DaemonState(running: true, pid: nil, stale: nil, refreshError: nil, host: nil, hosts: nil), surfaces: [], sessions: [inProject("PA", "P"), inProject("QA", "Q")], totalSessions: 2, queue: [], channels: [], relays: [], history: [], codexRecentHours: 24, busyDelivery: nil, projects: projects)
        }
        let projectP = ProjectState(id: "P", displayName: "P", checkouts: [ProjectState.Checkout(host: laptop, projectId: "P", rootPath: "/work/P")])
        let projectQ = ProjectState(id: "Q", displayName: "Q", checkouts: [ProjectState.Checkout(host: laptop, projectId: "Q", rootPath: "/work/Q")])
        let scopedModel = AgenthailModel(connecting: false)
        scopedModel.adopt(catalog([projectP, projectQ]))
        let scoped = scopedModel.openPane()
        scoped.showScope(project: "P")
        check(scoped.scope == .project("P") && scoped.shownProjectID == "P" && !scoped.showsInbox, "a project tile scopes the window and shows its project")
        scoped.select("PA")
        check(scoped.scope == .project("P") && scoped.selectedSessionID == "PA" && scoped.shownProjectID == nil, "opening one of its sessions keeps the scope")
        scoped.showScope(project: "P")
        check(scoped.scope == .project("P") && scoped.shownProjectID == "P" && scoped.selectedSessionID == nil, "its tile goes back to the project")
        scoped.select("QA")
        check(scoped.scope == .all && scoped.selectedSessionID == "QA", "a session from another project leaves the scope")
        scoped.showScope(project: "P")
        scoped.showInbox()
        check(scoped.showsInbox && scoped.scope == .inbox && scoped.shownProjectID == nil, "Inbox replaces a project scope")
        scoped.showAll()
        check(scoped.scope == .all && scoped.shownProjectID == nil, "All after the Inbox")
        scoped.select("QA")
        scoped.showProject("P")
        check(scoped.scope == .all && scoped.shownProjectID == "P", "a sidebar project header opens the project without scoping")
        scoped.showAll()
        check(scoped.scope == .all && scoped.shownProjectID == nil, "All closes a project opened from its header")
        tabbed.select("A")
        tabbed.showProject("P")
        tabbed.showAll()
        check(tabbed.shownProjectID == nil && tabbed.selectedSessionID == "A", "with tabs, All closes the project and shows the active tab")
        check(PaneScope.project("P").keeps(projectID: "P") && !PaneScope.project("P").keeps(projectID: "Q") && !PaneScope.project("P").keeps(projectID: nil) && PaneScope.all.keeps(projectID: nil), "the list and search stay inside a project scope")
        scoped.showScope(project: "P")
        scoped.openNewSession()
        check(scoped.scope == .project("P") && scoped.newSession?.form.folder == "/work/P", "New Session in a project scope starts in that project: \(scoped.newSession?.form.folder ?? "none")")
        scoped.select("PA")
        scoped.showScope(project: "P")
        scopedModel.adopt(catalog([projectQ]))
        scoped.reconcile()
        check(scoped.scope == .all && scoped.shownProjectID == nil, "a scoped project that disappears falls back to All with no stale project pane")
        var archivedQ = projectQ
        archivedQ.archived = true
        scoped.showScope(project: "Q")
        scopedModel.adopt(catalog([archivedQ]))
        scoped.reconcile()
        check(scoped.scope == .all && scoped.shownProjectID == nil, "a scoped project that is archived falls back to All")
        scoped.showScope(project: "Q")
        scoped.reconcile()
        check(scoped.scope == .project("Q"), "an archived project chosen from More stays the scope")
        scopedModel.adopt(catalog([projectQ]))
        scoped.reconcile()
        check(scoped.scope == .project("Q"), "unarchiving the scoped project keeps the scope")
        scopedModel.adopt(catalog([archivedQ]))
        scoped.reconcile()
        check(scoped.scope == .all && scoped.shownProjectID == nil, "archiving it again falls back to All")

        let watched = model.openPane()
        watched.select("E")
        check(PaneChanges.trackedFields(of: watched) == PaneChanges.trackedCount, "PaneChanges reads every tracked pane property: \(PaneChanges.trackedFields(of: watched)) tracked, \(PaneChanges.trackedCount) read")
        let changes = PaneChanges(watched)
        watched.composer = "a"
        check(!watched.draftIsEmpty && changes.count == 1, "typing the first character changes the pane once: \(changes.count)")
        watched.composer = "ab"
        watched.composer = "abc"
        check(changes.count == 1, "further typing does not change the pane: \(changes.count)")
        watched.composer = "  "
        check(watched.draftIsEmpty && changes.count == 2, "clearing the draft changes the pane: \(changes.count)")
        model.draft(for: "E").text = "from another pane"
        check(!watched.draftIsEmpty, "edits from a pane sharing the draft are observed")
        watched.select("F")
        check(watched.draftIsEmpty, "a new session's empty draft is observed")
        watched.composerDraft.attachments = [ComposerAttachment(name: "shot.png", data: Data("synthetic".utf8), mediaType: "image/png")]
        check(!watched.draftIsEmpty && !watched.composerDraft.isEmpty, "an attachment alone makes the draft sendable")
        watched.composerDraft.attachments = []
        check(watched.draftIsEmpty, "removing the last attachment empties the draft")
        let columns = PaneChanges(watched) { _ = ($0.sidebarDocks, $0.sidebarOverlay, $0.inspectorVisible, $0.inspectorDocks, $0.inspectorOverlay) }
        let selection = PaneChanges(watched) { _ = $0.selectedSessionID }
        let unseen = PaneChanges(watched) { _ = $0.model.finishedUnseen }
        watched.select("E")
        check(selection.count >= 1 && columns.count == 0, "a selection change reaches selection readers only: selection \(selection.count), columns \(columns.count)")
        check(unseen.count == 0, "selecting a session that was not finished-unseen leaves its readers alone: \(unseen.count)")

        func conflict(_ json: String) -> AgenthailAPIError { AgenthailAPI.streamConflict(Data(json.utf8)) }
        if case .streamGap = conflict(#"{"error":{"code":"stream_gap","message":"gone"}}"#) {} else { check(false, "a retained-cursor conflict is a gap") }
        if case .streamUnsupported = conflict(#"{"error":{"code":"stream_unsupported","message":"no stream"}}"#) {} else { check(false, "a session without a live stream is not a gap") }
        if case .request(409, "Codex is unavailable") = conflict(#"{"error":{"code":"transport_unavailable","message":"Codex is unavailable"}}"#) {} else { check(false, "other conflicts keep their message and are not gaps") }
        if case .request(409, _) = conflict("not json") {} else { check(false, "an unreadable conflict is not a gap") }

        let detailJSON = #"{"session":{"id":"R","surface":"codex","name":"r","status":"idle","lastActive":"2026-10-04T12:00:00Z"},"exchanges":[],"capabilities":{"send":true,"stream":true,"reply":true,"goal":false,"compact":true,"model":true,"interrupt":true,"steer":true},"readOnly":false,"readOnlyReason":"","timeline":{"items":[],"nextBefore":null,"truncated":false}}"#
        var detailRequests = 0
        let flaky = try! StubServer { line, _ in
            guard line.contains("/api/v1/session?") else { return StubServer.reply("404 Not Found", "{}") }
            detailRequests += 1
            return detailRequests == 1 ? StubServer.reply("200 OK", detailJSON) : StubServer.reply("500 Internal Server Error", #"{"error":{"message":"refresh failed"}}"#)
        }
        let flakyPort = await flaky.ready()
        let live = AgenthailModel(connecting: false, api: AgenthailAPI(baseURL: URL(string: "http://127.0.0.1:\(flakyPort)")!, token: "t", session: URLSession(configuration: .ephemeral)))
        let livePane = live.openPane()
        livePane.select("R")
        for _ in 0..<60 where livePane.detail == nil { try? await Task.sleep(for: .milliseconds(50)) }
        check(livePane.detail?.session.id == "R" && !livePane.detailStale, "the first load shows the session")
        livePane.sessionChanged("R")
        for _ in 0..<60 where !livePane.detailRefreshFailed { try? await Task.sleep(for: .milliseconds(50)) }
        check(livePane.detail?.session.id == "R" && livePane.detailStale && livePane.detailRefreshFailed, "a failed refresh keeps the last content and shows that it could not refresh")
        live.closePane(livePane)
        flaky.stop()

        let journaledJSON = detailJSON.replacingOccurrences(of: #""readOnly":false"#, with: #""journalSeq":100,"readOnly":false"#)
        var journaledRequests: [String] = []
        let journaled = try! StubServer { line, _ in
            journaledRequests.append(line)
            if line.contains("/api/v1/session-stream?") { return "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n" }
            if line.contains("/api/v1/session?") { return StubServer.reply("200 OK", journaledJSON) }
            return StubServer.reply("404 Not Found", "{}")
        }
        let journaledPort = await journaled.ready()
        let journaledModel = AgenthailModel(connecting: false, api: AgenthailAPI(baseURL: URL(string: "http://127.0.0.1:\(journaledPort)")!, token: "t", session: URLSession(configuration: .ephemeral)))
        let journaledPane = journaledModel.openPane()
        journaledPane.select("R")
        for _ in 0..<60 where !journaledRequests.contains(where: { $0.contains("/api/v1/session-stream?") }) { try? await Task.sleep(for: .milliseconds(50)) }
        let streamIndex = journaledRequests.firstIndex { $0.contains("/api/v1/session-stream?") }
        let detailIndex = journaledRequests.firstIndex { $0.contains("/api/v1/session?") }
        check(streamIndex != nil && journaledRequests[streamIndex!].contains("after=100"), "the live stream resumes after the loaded journal position: \(journaledRequests)")
        check(detailIndex != nil && detailIndex! < streamIndex!, "the live stream opens after the first load")
        journaledModel.closePane(journaledPane)
        journaled.stop()

        var lateStreamRequests: [String] = []
        let lateStream = try! StubServer { line, _ in
            if line.contains("/api/v1/session-stream?") {
                lateStreamRequests.append(line)
                if lateStreamRequests.count == 1 {
                    return StubServer.reply("409 Conflict", #"{"error":{"code":"stream_unsupported","message":"This session does not expose a live stream."}}"#)
                }
                return "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n"
            }
            if line.contains("/api/v1/session?") { return StubServer.reply("200 OK", journaledJSON) }
            return StubServer.reply("404 Not Found", "{}")
        }
        let lateStreamPort = await lateStream.ready()
        let lateStreamModel = AgenthailModel(connecting: false, api: AgenthailAPI(baseURL: URL(string: "http://127.0.0.1:\(lateStreamPort)")!, token: "t", session: URLSession(configuration: .ephemeral)))
        func newSession(stream: Bool) -> SessionState {
            var capabilities = Capabilities()
            capabilities.stream = stream
            return SessionState(id: "R", surface: "claude", name: "new", alias: nil, status: "busy", lastActive: nil, queueCount: 0, open: true, current: true, currentReason: nil, capabilities: capabilities, readOnly: nil, readOnlyReason: nil)
        }
        lateStreamModel.snapshot = DashboardSnapshot(updatedAt: "2026-10-22T08:28:26Z", eventCursor: 1, hostEpoch: "h", catalogSeq: 1, daemon: DaemonState(running: true, pid: 1, stale: false, refreshError: nil), surfaces: [], sessions: [newSession(stream: false)], totalSessions: 1, queue: [], channels: [], relays: [], history: [], codexRecentHours: 5, busyDelivery: "queue")
        let lateStreamPane = lateStreamModel.mainPane!
        lateStreamPane.select("R")
        for _ in 0..<60 where lateStreamRequests.isEmpty { try? await Task.sleep(for: .milliseconds(50)) }
        let lateDetailDeadline = Date().addingTimeInterval(5)
        while lateStreamPane.detail == nil || lateStreamPane.pageReadsInFlight > 0, Date() < lateDetailDeadline { try? await Task.sleep(for: .milliseconds(20)) }
        check(lateStreamRequests.count == 1, "a session without a stream yet is asked once: \(lateStreamRequests)")
        let gainedStream = String(decoding: try! JSONEncoder().encode(newSession(stream: true)), as: UTF8.self)
        let upserted = "{\"stream\":\"catalog\",\"seq\":2,\"type\":\"session.upserted\",\"data\":{\"session\":\(gainedStream)}}"
        lateStreamModel.applyCatalogEvents([try! JSONDecoder().decode(CatalogStreamEvent.self, from: Data(upserted.utf8))])
        for _ in 0..<60 where lateStreamRequests.count < 2 { try? await Task.sleep(for: .milliseconds(50)) }
        check(lateStreamRequests.count >= 2 && lateStreamRequests[1].contains("after=100"), "the live stream starts once a new session gains it, from the reloaded journal position: \(lateStreamRequests)")
        lateStreamPane.close()
        lateStream.stop()
        func page(_ range: ClosedRange<Int>, before: Int) -> String {
            let items = range.map { #"{"id":"i\#($0)","kind":"message","role":"assistant","title":"assistant","text":"row \#($0)","truncated":false}"# }.joined(separator: ",")
            return detailJSON.replacingOccurrences(of: #""timeline":{"items":[],"nextBefore":null,"truncated":false}"#, with: #""timeline":{"items":["# + items + #"],"nextBefore":\#(before),"truncated":false}"#)
        }
        var pages = [page(1...20, before: 50), page(2...21, before: 51), page(40...59, before: 70)]
        let paging = try! StubServer { line, _ in
            guard line.contains("/api/v1/session?") else { return StubServer.reply("404 Not Found", "{}") }
            return StubServer.reply("200 OK", pages.count > 1 ? pages.removeFirst() : pages[0])
        }
        let pagingPort = await paging.ready()
        let pagingModel = AgenthailModel(connecting: false, api: AgenthailAPI(baseURL: URL(string: "http://127.0.0.1:\(pagingPort)")!, token: "t", session: URLSession(configuration: .ephemeral)))
        let pagingPane = pagingModel.openPane()
        pagingPane.select("R")
        for _ in 0..<60 where pagingPane.detail == nil { try? await Task.sleep(for: .milliseconds(50)) }
        await pagingPane.loadSession("R")
        check(pagingPane.timelineItems.map(\.id) == (1...21).map { "i\($0)" } && pagingPane.olderCursor == 50, "a refreshed page keeps the rows that fell off its start, in order, with the earlier cursor: \(pagingPane.timelineItems.map(\.id)) \(String(describing: pagingPane.olderCursor))")
        await pagingPane.loadSession("R")
        check(pagingPane.timelineItems.map(\.id) == (40...59).map { "i\($0)" } && pagingPane.olderCursor == 70, "a page that does not overlap the shown rows replaces them rather than joining across a gap: \(pagingPane.timelineItems.map(\.id))")
        pagingModel.closePane(pagingPane)
        paging.stop()

        let offline = AgenthailModel(connecting: false, api: AgenthailAPI(baseURL: URL(string: "http://127.0.0.1:9")!, token: "t", session: URLSession(configuration: .ephemeral)))
        let offlinePane = offline.openPane()
        offline.operationError = "An action failed."
        offlinePane.select("unreachable")
        for _ in 0..<40 where offlinePane.detailLoadError == nil { try? await Task.sleep(for: .milliseconds(50)) }
        check(offlinePane.detailLoadError != nil && offlinePane.detail == nil, "a failed first load is shown on the pane while it retries")
        check(offline.operationError == "An action failed.", "a failed session load leaves another operation's error alone")
        offline.closePane(offlinePane)
        let picture = ComposerAttachment(name: "a picture.png", data: Data("synthetic picture".utf8), mediaType: "image/png")
        let sent = await withCheckedContinuation { done in
            offline.send(" look at this ", attachments: [picture], to: "X") { done.resume(returning: $0) }
        }
        let unanswered = offline.localSends["X"]?.first
        check(!sent && unanswered?.unconfirmed == true && unanswered?.failure == nil && unanswered?.text == "look at this" && unanswered?.attachments == [picture], "an unanswered send stays in the transcript with its attachments, not confirmed and retrying")
        check(offline.draft(for: "X").text.isEmpty && offline.draft(for: "X").attachments.isEmpty, "an unanswered send is not also restored to the composer")
        if let unanswered { offline.discardSend(unanswered, in: "X") }
        let catalog = AgenthailModel(connecting: false)
        let codexSurface = try! JSONDecoder().decode(SurfaceState.self, from: Data(#"{"name":"codex","connected":true,"health":"healthy","capabilities":{"send":true,"stream":true,"reply":true,"goal":false,"compact":true,"model":true,"interrupt":true,"steer":true}}"#.utf8))
        catalog.snapshot = DashboardSnapshot(updatedAt: "2026-10-04T12:00:00Z", eventCursor: 1, hostEpoch: "h", catalogSeq: 1, daemon: DaemonState(running: true, pid: 1, stale: false, refreshError: nil), surfaces: [codexSurface], sessions: [], totalSessions: 0, queue: [], channels: [], relays: [], history: [], codexRecentHours: 5, busyDelivery: "queue")
        let healthEvent = try! JSONDecoder().decode(CatalogStreamEvent.self, from: Data(#"{"stream":"catalog","seq":2,"type":"surface.health","data":{"surface":"codex","health":"degraded","detail":"bridge closed","runtime":{"name":"Codex Desktop bridge","reachable":false,"durable":false,"problem":"bridge-unavailable","detail":"bridge closed","remediation":"run the launch command"}}}"#.utf8))
        catalog.applyCatalogEvents([healthEvent])
        check(catalog.snapshot?.surfaces.first?.runtime?.advice.isEmpty == false && catalog.snapshot?.surfaces.first?.health == "degraded", "a streamed surface health change keeps its runtime advice")
        let rekeyed = AgenthailModel(connecting: false)
        let retired = SessionState(id: "session_old", surface: "claude", name: "worker", alias: "worker", status: "idle", lastActive: nil, queueCount: 0, open: true, current: true, currentReason: nil, capabilities: Capabilities(), readOnly: nil, readOnlyReason: nil)
        rekeyed.snapshot = DashboardSnapshot(updatedAt: "2026-10-18T12:00:00Z", eventCursor: 1, hostEpoch: "h", catalogSeq: 1, daemon: DaemonState(running: true, pid: 1, stale: false, refreshError: nil), surfaces: [], sessions: [retired], totalSessions: 1, queue: [], channels: [], relays: [], history: [], codexRecentHours: 5, busyDelivery: "queue")
        let following = rekeyed.openPane()
        following.select("session_old")
        rekeyed.draft(for: "session_old").text = "unsent"
        rekeyed.applyCatalogEvents([try! JSONDecoder().decode(CatalogStreamEvent.self, from: Data(#"{"stream":"catalog","seq":2,"type":"session.removed","data":{"sessionId":"session_old","surface":"claude","reason":"rekeyed","rekeyedTo":"conversation-a"}}"#.utf8))])
        check(following.selectedSessionID == "conversation-a" && following.removedSession == nil, "a pane on a rekeyed session follows it to its conversation id")
        check(rekeyed.draft(for: "conversation-a").text == "unsent", "a rekeyed session keeps its draft")
        let restored = rekeyed.openPane()
        restored.select("session_old")
        check(restored.selectedSessionID == "conversation-a", "a window restored with a retired id opens the conversation")
        let lateReply = await rekeyed.reply("late answer", to: "session_old", connectionTimeout: .milliseconds(50))
        check(!lateReply && rekeyed.draft(for: "conversation-a").text.contains("late answer"), "a notification reply to a retired id goes to the conversation")
        let cold = AgenthailModel(connecting: false)
        cold.openSession(reference: "session_old")
        let coldReply = Task { await cold.reply("cold answer", to: "session_old", connectionTimeout: .seconds(5)) }
        try? await Task.sleep(for: .milliseconds(50))
        let conversation = SessionState(id: "conversation-a", surface: "claude", name: "worker", alias: "worker", status: "idle", lastActive: nil, queueCount: 0, open: true, current: true, currentReason: nil, capabilities: Capabilities(), readOnly: nil, readOnlyReason: nil)
        var hydrated = DashboardSnapshot(updatedAt: "2026-10-18T12:00:00Z", eventCursor: 1, hostEpoch: "h", catalogSeq: 1, daemon: DaemonState(running: true, pid: 1, stale: false, refreshError: nil), surfaces: [], sessions: [conversation], totalSessions: 1, queue: [], channels: [], relays: [], history: [], codexRecentHours: 5, busyDelivery: "queue")
        hydrated.rekeyed = ["session_old": "conversation-a"]
        cold.adopt(hydrated)
        check(cold.mainPane.selectedSessionID == "conversation-a", "a notification opened before the first snapshot opens the rekeyed conversation")
        let coldDelivered = await coldReply.value
        check(!coldDelivered && cold.draft(for: "conversation-a").text.contains("cold answer") && cold.draft(for: "session_old").text.isEmpty, "a reply sent before the first snapshot resolves the rekey once it loads")
        let disconnected = AgenthailModel(connecting: false)
        var rejected: Bool?
        disconnected.send("look", attachments: [picture], to: "Z") { rejected = !$0 }
        check(rejected == true && disconnected.draft(for: "Z").text == "look" && disconnected.draft(for: "Z").attachments == [picture], "a send with no connection keeps the draft")

        let stalledServer = try! StubServer { _, _ in "HTTP/1.1 409 Conflict\r\nContent-Type: application/json\r\nContent-Length: 200\r\n\r\n{\"error\":{\"code\":\"stream_un" }
        let port = await stalledServer.ready()
        let stalledAPI = AgenthailAPI(baseURL: URL(string: "http://127.0.0.1:\(port)")!, token: "t", session: URLSession(configuration: .ephemeral))
        let started = Date()
        do {
            try await stalledAPI.streamSession(id: "S", after: 0, onConnected: {}, onEvent: { _ in })
            check(false, "a stalled conflict ends the stream with an error")
        } catch AgenthailAPIError.request(409, _) {
        } catch {
            check(false, "a stalled conflict body is reported as a plain conflict, got \(error)")
        }
        check(Date().timeIntervalSince(started) < 5, "a stalled conflict body stops waiting within a few seconds")
        stalledServer.stop()

        func item(_ seq: Int) -> String {
            "id: \(seq)\nevent: item\ndata: {\"stream\":\"session\",\"sessionId\":\"S\",\"seq\":\(seq),\"type\":\"item\",\"data\":{\"itemId\":\"i\(seq)\",\"version\":1,\"op\":\"upsert\",\"kind\":\"message\",\"ts\":\"2026-10-04T12:00:00Z\",\"truncated\":false}}\n\n"
        }
        let openServer = try! StubServer { _, _ in "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n" + item(1) + item(2) }
        let openPort = await openServer.ready()
        let openAPI = AgenthailAPI(baseURL: URL(string: "http://127.0.0.1:\(openPort)")!, token: "t", session: URLSession(configuration: .ephemeral))
        let received = ReceivedSequences()
        let streaming = Task {
            try? await openAPI.streamSession(id: "S", after: 0, onConnected: {}, onEvent: { await received.add($0.seq) })
            await received.finish()
        }
        let deadline = Date().addingTimeInterval(5)
        while await received.values.count < 2, Date() < deadline { try? await Task.sleep(for: .milliseconds(20)) }
        check(await received.values == [1, 2], "events on a stream that stays open arrive as they are sent")
        streaming.cancel()
        let cancelDeadline = Date().addingTimeInterval(3)
        while await !received.finished, Date() < cancelDeadline { try? await Task.sleep(for: .milliseconds(20)) }
        check(await received.finished, "cancelling a silent open stream ends it")
        openServer.stop()

        var actions: [String] = []
        var failUnarchive = false
        let archive = try! StubServer { request, _ in
            guard request.contains("session-unarchive") else { return StubServer.reply("200 OK", "{}") }
            actions.append(request)
            return failUnarchive ? StubServer.reply("500 Internal Server Error", #"{"error":{"message":"unarchive failed"}}"#) : StubServer.reply("200 OK", "{}")
        }
        let archivePort = await archive.ready()
        let archiveModel = AgenthailModel(connecting: false, api: AgenthailAPI(baseURL: URL(string: "http://127.0.0.1:\(archivePort)")!, token: "t", session: URLSession(configuration: .ephemeral)))
        let archivePane = archiveModel.openPane()
        let noticeA = SessionState(id: "NA", surface: "codex", name: "a", alias: nil, status: "idle", lastActive: nil, queueCount: 0, open: true, current: false, currentReason: nil, capabilities: Capabilities(), readOnly: nil, readOnlyReason: nil)
        let noticeB = SessionState(id: "NB", surface: "codex", name: "b", alias: nil, status: "idle", lastActive: nil, queueCount: 0, open: true, current: false, currentReason: nil, capabilities: Capabilities(), readOnly: nil, readOnlyReason: nil)
        archivePane.archivedTab = noticeA
        archivePane.archivedTab = noticeB
        await archivePane.unarchiveTab(noticeA)
        check(actions.count == 1 && actions[0].contains("\"NA\"") && !actions[0].contains("\"NB\""), "Unarchive acts on the notice that was clicked: \(actions)")
        check(archivePane.archivedTab?.id == "NB" && archivePane.archivedTabError == nil, "a newer notice stays after the older one is unarchived")
        failUnarchive = true
        await archivePane.unarchiveTab(noticeB)
        check(archivePane.archivedTab?.id == "NB" && archivePane.archivedTabError?.contains("unarchive failed") == true, "a failed unarchive keeps the notice with the reason: \(String(describing: archivePane.archivedTabError))")
        archivePane.archivedTab = nil
        await archivePane.unarchiveTab(noticeA)
        check(archivePane.archivedTab?.id == "NA" && archivePane.archivedTabError != nil, "a failure after dismissal brings the notice back with the reason")
        archiveModel.closePane(archivePane)
        archive.stop()
        var cancels: [String] = []
        var steerSends: [String] = []
        let queueServer = try! StubServer { request, _ in
            if request.contains("\"action\":\"send\"") {
                steerSends.append(request)
                if request.contains("dropped by claude") { return StubServer.reply("200 OK", #"{"ok":true,"result":{"evidence":"failed","status":"failed","detail":"Claude dropped this message without passing it to the model."}}"#) }
                return request.contains("will not arrive") ? StubServer.reply("500 Internal Server Error", #"{"error":{"message":"no route"}}"#) : StubServer.reply("200 OK", "{}")
            }
            guard request.contains("queue-cancel") else { return StubServer.reply("200 OK", "{}") }
            cancels.append(request)
            if request.contains("\"queueId\":5") { return StubServer.reply("200 OK", #"{"ok":true,"result":{"message":"with files","attachments":[{"id":"up-1","name":"shot.png","mediaType":"image/png","bytes":7},{"id":"up-2","name":"gone.txt","mediaType":"text/plain","bytes":1,"missing":true}]}}"#) }
            if request.contains("\"queueId\":8") { return StubServer.reply("200 OK", #"{"ok":true,"result":{"message":7}}"#) }
            return request.contains("\"queueId\":3") || request.contains("\"queueId\":7") ? StubServer.reply("409 Conflict", #"{"error":{"message":"already delivering"}}"#) : StubServer.reply("200 OK", "{}")
        }
        let queuePort = await queueServer.ready()
        let queueModel = AgenthailModel(connecting: false, api: AgenthailAPI(baseURL: URL(string: "http://127.0.0.1:\(queuePort)")!, token: "t", session: URLSession(configuration: .ephemeral)))
        func queued(_ id: Int64, _ message: String) -> QueueState {
            try! JSONDecoder().decode(QueueState.self, from: Data(#"{"id":\#(id),"sessionId":"Q","target":"q","message":"\#(message)","status":"pending","attempts":0,"queuedAt":"2026-10-22T12:00:00.000000000Z","evidence":""}"#.utf8))
        }
        queueModel.draft(for: "Q").text = "draft"
        queueModel.takeBackQueued([queued(2, "second"), queued(1, "first")], sessionID: "Q")
        for _ in 0..<60 where queueModel.draft(for: "Q").text == "draft" { try? await Task.sleep(for: .milliseconds(50)) }
        check(queueModel.draft(for: "Q").text == "first\n\nsecond\n\ndraft" && cancels.count == 2 && cancels[0].contains("\"queueId\":1"), "queued messages come back ahead of the draft, oldest first: \(queueModel.draft(for: "Q").text.debugDescription)")
        queueModel.draft(for: "Q").text = ""
        check(await finished(queueModel.takeBackQueued([queued(4, "after"), queued(3, "on its way")], sessionID: "Q")), "the take-back finishes")
        check(queueModel.draft(for: "Q").text == "" && cancels.count == 3 && queueModel.operationError?.contains("already delivering") == true, "a message that can't be cancelled stays queued, and later ones stay behind it: \(queueModel.draft(for: "Q").text.debugDescription) \(cancels.count)")
        queueModel.operationError = nil
        queueModel.takeBackQueued([queued(5, "row text")], sessionID: "Q")
        for _ in 0..<60 where queueModel.draft(for: "Q").attachments.isEmpty { try? await Task.sleep(for: .milliseconds(50)) }
        check(queueModel.draft(for: "Q").text == "with files" && queueModel.draft(for: "Q").attachments.map(\.uploaded?.id) == ["up-1"], "take-back restores the reply's message and attachments")
        check(queueModel.operationError?.contains("gone.txt") == true, "a missing attachment is named")
        let cancelsBeforeSteer = cancels.count
        var attachedRow = queued(6, "with a file")
        attachedRow.attachments = [QueueAttachment(id: "up-3", name: "a.png", mediaType: "image/png", bytes: 1)]
        check(await finished(queueModel.steerQueued(attachedRow, capabilities: Capabilities(steer: true))), "a refused steer finishes")
        check(cancels.count == cancelsBeforeSteer, "an older computer's queued attachments are never cancelled to steer them")
        var takesImages = Capabilities(steer: true)
        takesImages.steerImages = true
        queueModel.steerQueued(attachedRow, capabilities: takesImages)
        for _ in 0..<60 where steerSends.isEmpty { try? await Task.sleep(for: .milliseconds(50)) }
        check(cancels.count == cancelsBeforeSteer + 1 && steerSends.first?.contains("\"busyDelivery\":\"steer\"") == true && steerSends.first?.contains("up-3") == true, "a queued image steers as a send that names its upload")
        var unsentRow = queued(9, "will not arrive")
        unsentRow.attachments = [QueueAttachment(id: "up-5", name: "b.png", mediaType: "image/png", bytes: 1)]
        queueModel.draft(for: "Q").text = ""
        queueModel.draft(for: "Q").attachments = []
        queueModel.operationError = nil
        queueModel.steerQueued(unsentRow, capabilities: takesImages)
        for _ in 0..<60 where queueModel.operationError == nil { try? await Task.sleep(for: .milliseconds(50)) }
        check(queueModel.draft(for: "Q").text == "will not arrive" && queueModel.draft(for: "Q").attachments.map(\.uploaded?.id) == ["up-5"] && queueModel.operationError?.contains("may not have reached") == true, "a steer that fails comes back with its attachments")
        queueModel.draft(for: "Q").text = ""
        queueModel.draft(for: "Q").attachments = []
        queueModel.operationError = nil
        var droppedRow = queued(10, "dropped by claude")
        droppedRow.attachments = [QueueAttachment(id: "up-6", name: "c.png", mediaType: "image/png", bytes: 1)]
        queueModel.steerQueued(droppedRow, capabilities: takesImages)
        for _ in 0..<60 where queueModel.outbox.rows["Q"]?.contains(where: { $0.text == "dropped by claude" }) != true { try? await Task.sleep(for: .milliseconds(50)) }
        let dropped = queueModel.outbox.rows["Q"]?.first { $0.text == "dropped by claude" }
        check(dropped?.failure == "Claude dropped this message without passing it to the model." && dropped?.status == nil && dropped?.canDelete == true && dropped?.attachments.map(\.uploaded?.id) == ["up-6"], "a steer Claude dropped shows as a failed send with the daemon's reason: \(String(describing: dropped))")
        queueModel.takeBackQueued([queued(5, "row text"), queued(7, "then fails")], sessionID: "Q")
        for _ in 0..<60 where queueModel.operationError == nil { try? await Task.sleep(for: .milliseconds(50)) }
        check(queueModel.operationError?.contains("already del") == true && queueModel.operationError?.contains("gone.txt") == true, "a later failure still names a missing attachment: \(queueModel.operationError ?? "")")
        check(queueModel.draft(for: "Q").text == "with files", "what was cancelled before the failure stays")
        queueModel.draft(for: "Q").text = ""
        queueModel.operationError = nil
        var unreadableRow = queued(8, "kept from the row")
        unreadableRow.attachments = [QueueAttachment(id: "up-4", name: "row.png", mediaType: "image/png", bytes: 1)]
        queueModel.draft(for: "Q").attachments = []
        queueModel.takeBackQueued([unreadableRow], sessionID: "Q")
        for _ in 0..<60 where queueModel.draft(for: "Q").text.isEmpty { try? await Task.sleep(for: .milliseconds(50)) }
        check(queueModel.draft(for: "Q").text == "kept from the row" && queueModel.draft(for: "Q").attachments.map(\.uploaded?.id) == ["up-4"], "an unreadable result falls back to the row")
        queueServer.stop()

        let unreachable = model.openPane()
        unreachable.archivedTab = noticeA
        await unreachable.unarchiveTab(noticeA)
        check(unreachable.archivedTab?.id == "NA" && unreachable.archivedTabError?.contains("connected") == true, "without a connection the notice stays and says why")

        let restoredTabs = { () -> SessionTabs in
            var tabs = SessionTabs()
            tabs.open("A")
            tabs.open(SessionTabs.newSession)
            return tabs
        }()
        UserDefaults.standard.set(try! JSONEncoder().encode(restoredTabs), forKey: "sessionTabs")
        let restoredModel = AgenthailModel(connecting: false)
        check(restoredModel.mainPane.tabs.active == SessionTabs.newSession && restoredModel.mainPane.newSession != nil, "a restored New Session tab has its draft before any snapshot")
        UserDefaults.standard.removeObject(forKey: "sessionTabs")

        let offlineModel = AgenthailModel(connecting: false)
        offlineModel.openNewSession(message: "while offline")
        let offlineDraft = offlineModel.mainPane.newSession
        offlineDraft?.form.folder = "/work/sample"
        check(offlineDraft?.form.message == "while offline" && offlineDraft?.canStart == false, "New Session opens while disconnected, and Start waits for the connection")
        if let offlineDraft {
            offlineDraft.hosts.receive(options: try! JSONDecoder().decode(SessionCreationOptions.self, from: Data(#"{"surfaces":[{"id":"claude","workspace":true}],"projects":[]}"#.utf8)), for: offlineDraft.hosts.generation)
            await offlineDraft.loadModels()
            check(offlineDraft.modelError == nil && offlineDraft.hosts.models["claude"] == nil, "models wait for the connection instead of failing, so reconnecting loads them")
        }
        UserDefaults.standard.removeObject(forKey: "sessionTabs")

        let launch = try! StubServer { request, _ in
            request.contains("\"surface\"") && request.contains("/api/v1/actions") ? StubServer.hold : StubServer.reply("200 OK", "{}")
        }
        let launchPort = await launch.ready()
        let launchModel = AgenthailModel(connecting: false, api: AgenthailAPI(baseURL: URL(string: "http://127.0.0.1:\(launchPort)")!, token: "t", session: URLSession(configuration: .ephemeral)))
        launchModel.snapshot = DashboardSnapshot(updatedAt: "2026-10-22T12:00:00Z", eventCursor: 1, hostEpoch: "h", catalogSeq: 1, daemon: DaemonState(running: true, pid: 1, stale: false, refreshError: nil), surfaces: [], sessions: [], totalSessions: 0, queue: [], channels: [], relays: [], history: [], codexRecentHours: 5, busyDelivery: "queue")
        launchModel.openNewSession()
        let launching = launchModel.mainPane.newSession!
        launching.hosts.receive(options: try! JSONDecoder().decode(SessionCreationOptions.self, from: Data(#"{"surfaces":[{"id":"claude","workspace":true}],"projects":[]}"#.utf8)), for: launching.hosts.generation)
        launching.form.folder = "/work/sample"
        launching.form.message = "first"
        check(launching.canStart, "a complete form can start: \(launching.form)")
        launching.start()
        launchModel.receiveSharedText("shared while starting")
        check(launching.starting && launching.form.message == "first", "text shared while starting waits")
        for _ in 0..<60 where launch.heldCount == 0 { try? await Task.sleep(for: .milliseconds(50)) }
        launch.release(StubServer.reply("200 OK", #"{"ok":true,"accepted":true}"#))
        for _ in 0..<60 where launching.submitted == nil { try? await Task.sleep(for: .milliseconds(50)) }
        launchModel.receiveSharedText("shared after submitting")
        check(launching.submitted != nil && launching.form.message == "first", "text shared after submitting waits: \(launching.form.message)")
        launching.reset()
        check(launching.form.message == "shared while starting\n\nshared after submitting", "held text arrives once the draft is editable, each piece once: \(launching.form.message)")
        launch.stop()
        UserDefaults.standard.removeObject(forKey: "sessionTabs")
        func row(_ seq: Int, _ id: String, op: String = "upsert", kind: String = "message", text: String? = nil, reason: String? = nil) -> String {
            let item = text.map { #","item":{"id":"\#(id)","kind":"\#(kind)","role":"assistant","title":"\#(kind)","text":"\#($0)","truncated":false}"# } ?? ""
            let why = reason.map { #","reason":"\#($0)""# } ?? ""
            return #"{"stream":"session","sessionId":"D","seq":\#(seq),"type":"item","data":{"itemId":"\#(id)","version":1,"op":"\#(op)","kind":"\#(kind)","ts":"2026-10-04T12:00:00Z","truncated":false\#(why)}\#(item)}"#
        }
        func event(_ json: String) -> SessionStreamEvent { try! JSONDecoder().decode(SessionStreamEvent.self, from: Data(json.utf8)) }
        let pageJSON = #"{"session":{"id":"D","surface":"claude","name":"d","status":"busy","lastActive":"2026-10-04T12:00:00Z"},"journalSeq":100,"exchangeCount":0,"capabilities":{"send":true,"stream":true,"reply":true,"goal":false,"compact":true,"model":true,"interrupt":true,"steer":true},"readOnly":false,"readOnlyReason":"","timeline":{"items":[{"id":"a","kind":"message","role":"assistant","title":"message","text":"a1","truncated":false},{"id":"b","kind":"message","role":"assistant","title":"message","text":"b1","truncated":false}],"nextBefore":null,"truncated":false}}"#
        let page = try! JSONDecoder().decode(SessionDetail.self, from: Data(pageJSON.utf8))
        var older = [try! JSONDecoder().decode(TimelineItem.self, from: Data(#"{"id":"old","kind":"message","title":"message","text":"o","truncated":false}"#.utf8))]
        let updated = SessionPane.applying(event(row(101, "a", text: "a2")), to: page, older: &older)
        check(updated?.timeline?.items.map(\.id) == ["a", "b"] && updated?.timeline?.items.first?.text == "a2", "an updated row keeps its place with its new content, as a reload reads it")
        let olderUpdated = SessionPane.applying(event(row(101, "old", text: "o2")), to: updated!, older: &older)
        check(olderUpdated?.timeline?.items.map(\.id) == ["a", "b"] && older.map(\.text) == ["o2"], "an update to an earlier page's row changes it there")
        let toolPage = SessionPane.applying(event(row(102, "result", kind: "toolResult", text: "running")), to: SessionPane.applying(event(row(101, "call", kind: "toolCall", text: "run")), to: page, older: &older)!, older: &older)!
        let afterTool = SessionPane.applying(event(row(103, "reply", text: "next")), to: toolPage, older: &older)!
        let finished = SessionPane.applying(event(row(104, "result", kind: "toolResult", text: "done")), to: afterTool, older: &older)
        check(finished?.timeline?.items.map(\.id) == ["a", "b", "call", "result", "reply"] && finished?.timeline?.items[3].text == "done", "a tool result that finishes mid-turn stays under its call: \(finished?.timeline?.items.map(\.id) ?? [])")
        let removed = SessionPane.applying(event(row(102, "old", op: "remove")), to: updated!, older: &older)
        check(removed != nil && older.isEmpty, "a removed row leaves the older rows too")
        let sourceFailed = SessionPane.applying(event(row(103, "e:source", op: "reset", kind: "source-error", reason: "source down")), to: removed!, older: &older)
        check(sourceFailed?.timeline?.unavailableReason == "source down" && sourceFailed?.timeline?.items.count == 2, "a source error is shown as the page shows it, without dropping rows")
        let recovered = SessionPane.applying(event(row(104, "c", text: "c1")), to: sourceFailed!, older: &older)
        check(recovered?.timeline?.unavailableReason == nil, "a later row clears the source error, as a reload does")
        check(SessionPane.applying(event(row(105, "x")), to: page, older: &older) == nil, "a row without the page's item is not guessed at")

        var pageRequests = 0
        var requestReads = 0
        let turnPageJSON = pageJSON.replacingOccurrences(of: #""journalSeq":100"#, with: #""journalSeq":104,"context":{"usedTokens":5000,"contextWindow":10000,"compacting":false,"compactionCount":0}"#)
            .replacingOccurrences(of: #"{"id":"a","kind":"message","role":"assistant","title":"message","text":"a1","truncated":false},{"id":"b","kind":"message","role":"assistant","title":"message","text":"b1","truncated":false}"#, with: #"{"id":"a","kind":"message","role":"assistant","title":"message","text":"a2","truncated":false},{"id":"c","kind":"message","role":"assistant","title":"message","text":"c1","truncated":false},{"id":"d","kind":"done","role":"assistant","title":"done","text":"","truncated":false}"#)
        func frame(_ seq: Int, _ json: String) -> String { "id: \(seq)\nevent: item\ndata: \(json)\n\n" }
        let turnRows = [frame(101, row(101, "c", text: "c1")), frame(102, row(102, "a", text: "a2")), frame(103, row(103, "b", op: "remove"))]
        let streamingServer = try! StubServer { line, _ in
            if line.contains("/api/v1/session-stream?") {
                return "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n" + turnRows.joined()
            }
            if line.contains("/api/v1/session?") {
                pageRequests += 1
                return pageRequests == 1 ? StubServer.reply("200 OK", pageJSON) : StubServer.hold
            }
            if line.contains("/api/v1/requests?") {
                requestReads += 1
                return requestReads == 1 || requestReads == 3 ? StubServer.hold : StubServer.reply("200 OK", #"{"permissionMode":"default","requests":[]}"#)
            }
            if line.contains("/api/v1/actions") { return StubServer.reply("200 OK", "{}") }
            return StubServer.reply("404 Not Found", "{}")
        }
        let streamingPort = await streamingServer.ready()
        let streamingModel = AgenthailModel(connecting: false, api: AgenthailAPI(baseURL: URL(string: "http://127.0.0.1:\(streamingPort)")!, token: "t", session: URLSession(configuration: .ephemeral)))
        let streamingPane = streamingModel.openPane()
        let shownTimelines = TimelineRecorder(streamingPane)
        let olderShown = PaneChanges(streamingPane) { _ = $0.olderItems }
        streamingPane.select("D")
        let rowsDeadline = Date().addingTimeInterval(5)
        while streamingPane.timelineItems.map(\.id) != ["a", "c"], Date() < rowsDeadline { try? await Task.sleep(for: .milliseconds(20)) }
        check(await settled(streamingPane), "the pane settles after streamed rows")
        check(pageRequests == 1, "streamed rows apply without reading the page again: \(pageRequests) page reads, rows \(streamingPane.timelineItems.map(\.id))")
        check(streamingPane.streamedRows.isEmpty, "rows applied with no page read in flight are not kept: \(streamingPane.streamedRows.count)")
        check(!shownTimelines.shown.contains(["a", "b", "c"]), "rows that arrive together render once: \(shownTimelines.shown)")
        check(olderShown.count <= 2, "rows that leave the earlier pages alone do not change them: \(olderShown.count) changes")
        shownTimelines.stop()
        let completion = PaneChanges(streamingPane) { _ = $0.detail }
        streamingServer.push(frame(104, row(104, "d", kind: "done", text: "")), to: "session-stream")
        let turnDeadline = Date().addingTimeInterval(5)
        while pageRequests < 2, Date() < turnDeadline { try? await Task.sleep(for: .milliseconds(20)) }
        streamingServer.push(frame(105, row(105, "e", text: "e1")), to: "session-stream")
        let lateDeadline = Date().addingTimeInterval(5)
        while streamingPane.timelineItems.last?.id != "e", Date() < lateDeadline { try? await Task.sleep(for: .milliseconds(20)) }
        streamingServer.release(StubServer.reply("200 OK", turnPageJSON))
        check(await settled(streamingPane), "the pane settles after the turn's page lands")
        check(pageRequests == 2, "a streamed turn reloads the page once, when it finishes, not per row: \(pageRequests) page reads")
        check(streamingPane.timelineItems.map(\.id) == ["a", "c", "d", "e"] && streamingPane.timelineItems[0].text == "a2", "a row streamed while the reload was in flight survives it, in the order a reload would show: \(streamingPane.timelineItems.map(\.id))")
        check(streamingPane.streamedRows.isEmpty, "the rows kept for a page read are dropped once it lands: \(streamingPane.streamedRows.count)")
        check(streamingPane.detail?.context?.usedTokens == 5000 && completion.count > 0, "a streamed turn's completion still reaches readers outside the transcript: context \(streamingPane.detail?.context?.usedTokens ?? -1), detail changes \(completion.count)")

        func pageAt(_ seq: Int, _ items: [(String, String)]) -> String {
            let rows = items.map { #"{"id":"\#($0.0)","kind":"message","role":"assistant","title":"message","text":"\#($0.1)","truncated":false}"# }.joined(separator: ",")
            return pageJSON.replacingOccurrences(of: #""journalSeq":100"#, with: #""journalSeq":\#(seq)"#)
                .replacingOccurrences(of: #"{"id":"a","kind":"message","role":"assistant","title":"message","text":"a1","truncated":false},{"id":"b","kind":"message","role":"assistant","title":"message","text":"b1","truncated":false}"#, with: rows)
        }
        Task { await streamingPane.loadSession("D") }
        let firstReadDeadline = Date().addingTimeInterval(5)
        while pageRequests < 3, Date() < firstReadDeadline { try? await Task.sleep(for: .milliseconds(20)) }
        Task { await streamingPane.loadSession("D") }
        let secondReadDeadline = Date().addingTimeInterval(5)
        while pageRequests < 4, Date() < secondReadDeadline { try? await Task.sleep(for: .milliseconds(20)) }
        streamingServer.push(frame(106, row(106, "a", text: "a3")), to: "session-stream")
        let updateDeadline = Date().addingTimeInterval(5)
        while streamingPane.timelineItems.first?.text != "a3", Date() < updateDeadline { try? await Task.sleep(for: .milliseconds(20)) }
        streamingServer.release(StubServer.reply("200 OK", pageAt(106, [("a", "a3"), ("c", "c1"), ("e", "e1")])))
        let newerDeadline = Date().addingTimeInterval(5)
        while streamingPane.pageReadsInFlight > 1, Date() < newerDeadline { try? await Task.sleep(for: .milliseconds(20)) }
        streamingServer.release(StubServer.reply("200 OK", pageAt(105, [("a", "a2"), ("c", "c1"), ("e", "e1")])))
        let landedDeadline = Date().addingTimeInterval(5)
        while streamingPane.pageReadsInFlight > 0, Date() < landedDeadline { try? await Task.sleep(for: .milliseconds(20)) }
        check(streamingPane.timelineItems.map(\.id) == ["a", "c", "e"] && streamingPane.timelineItems.first?.text == "a3", "an older page that lands last keeps an update streamed while both reads were open: \(streamingPane.timelineItems.map { "\($0.id)=\($0.text)" })")
        check(streamingPane.streamedRows.isEmpty, "rows kept for overlapping reads are dropped once the last lands: \(streamingPane.streamedRows.count)")
        let paneWatch = PaneChanges(streamingPane)
        let timelineWatch = TimelineRecorder(streamingPane)
        streamingServer.push(frame(107, row(107, "c", text: "c2")), to: "session-stream")
        let feedDeadline = Date().addingTimeInterval(5)
        while streamingPane.timelineItems.first(where: { $0.id == "c" })?.text != "c2", Date() < feedDeadline { try? await Task.sleep(for: .milliseconds(10)) }
        check(await settled(streamingPane), "the pane settles after publishing the streamed row")
        let paneChanges = paneWatch.count
        timelineWatch.stop()
        check(streamingPane.timelineItems.first(where: { $0.id == "c" })?.text == "c2", "a streamed row reaches the transcript: \(streamingPane.timelineItems.map { "\($0.id)=\($0.text)" })")
        check(timelineWatch.shown.count >= 2, "a streamed row notifies views that read the timeline: \(timelineWatch.shown)")
        check(paneChanges == 0, "a streamed row updates the transcript without republishing the pane: \(paneChanges) pane changes")

        let streamedSession = SessionState(id: "D", surface: "claude", name: "d", alias: nil, status: "busy", lastActive: nil, queueCount: 0, open: true, current: true, currentReason: nil, capabilities: Capabilities(), readOnly: false, readOnlyReason: nil)
        func listing(_ sessions: [SessionState]) -> DashboardSnapshot {
            DashboardSnapshot(updatedAt: "2026-10-04T12:00:00Z", eventCursor: 1, hostEpoch: "h", catalogSeq: 1, daemon: DaemonState(running: true, pid: 1, stale: false, refreshError: nil), surfaces: [], sessions: sessions, totalSessions: sessions.count, queue: [], channels: [], relays: [], history: [], codexRecentHours: 5, busyDelivery: "queue")
        }
        streamingModel.snapshot = listing([streamedSession])
        streamingPane.reconcile()
        let shownBeforeRemoval = streamingPane.timelineItems.map(\.id)
        streamingServer.push(frame(108, row(108, "f", text: "f1")), to: "session-stream")
        let pendingDeadline = Date().addingTimeInterval(5)
        while streamingPane.unpublishedDetail == nil, Date() < pendingDeadline { try? await Task.sleep(for: .milliseconds(5)) }
        streamingModel.snapshot = listing([])
        streamingPane.reconcile()
        check(await settled(streamingPane), "the pane settles after its session is removed")
        check(streamingPane.removedSession?.id == "D" && streamingPane.timelineItems.map(\.id) == shownBeforeRemoval, "a removed session does not publish a row it held back: \(streamingPane.timelineItems.map(\.id))")
        let pagesBeforeReturn = pageRequests
        streamingModel.snapshot = listing([streamedSession])
        streamingPane.reconcile()
        let reloadDeadline = Date().addingTimeInterval(5)
        while pageRequests == pagesBeforeReturn, Date() < reloadDeadline { try? await Task.sleep(for: .milliseconds(20)) }
        let responding = SessionState(id: "D", surface: "claude", name: "d", alias: nil, status: "busy", lastActive: nil, queueCount: 0, open: true, current: true, currentReason: nil, capabilities: Capabilities(respond: true), readOnly: false, readOnlyReason: nil)
        Task { await streamingPane.syncRequests(for: responding) }
        let requestDeadline = Date().addingTimeInterval(5)
        while requestReads == 0, Date() < requestDeadline { try? await Task.sleep(for: .milliseconds(20)) }
        let pagesBeforeFailure = pageRequests
        streamingModel.snapshot = listing([])
        streamingPane.reconcile()
        let failure = StubServer.reply("500 Internal Server Error", #"{"error":{"message":"gone"}}"#)
        streamingServer.release(failure, to: "/api/v1/session?")
        streamingServer.release(failure, to: "/api/v1/requests?")
        check(await settled(streamingPane), "the pane settles after its reads fail")
        check(pagesBeforeFailure > pagesBeforeReturn && requestReads == 1, "reads were open when the session was removed: pages \(pagesBeforeReturn)->\(pagesBeforeFailure), requests \(requestReads)")
        check(streamingPane.detailLoadError == nil && !streamingPane.detailStale && pageRequests == pagesBeforeFailure, "a read that fails after removal neither reports nor retries: error \(streamingPane.detailLoadError ?? "nil"), stale \(streamingPane.detailStale), pages \(pageRequests)")
        check(streamingPane.requestError == nil && streamingPane.requests == nil, "a request read that fails after removal is not shown: \(streamingPane.requestError ?? "nil")")
        streamingModel.snapshot = listing([responding])
        streamingPane.reconcile()
        let resyncDeadline = Date().addingTimeInterval(5)
        while streamingPane.requests == nil, Date() < resyncDeadline { try? await Task.sleep(for: .milliseconds(20)) }
        check(requestReads == 2 && streamingPane.requests?.permissionMode == "default", "a session that comes back reads its requests again: reads \(requestReads)")
        streamingPane.changeTurnSetting(TurnSetting.mode, to: "plan")
        let heldReadDeadline = Date().addingTimeInterval(5)
        while requestReads < 3, Date() < heldReadDeadline { try? await Task.sleep(for: .milliseconds(20)) }
        streamingModel.snapshot = listing([])
        streamingPane.reconcile()
        streamingModel.snapshot = listing([responding])
        streamingPane.reconcile()
        let freshReadDeadline = Date().addingTimeInterval(5)
        while streamingPane.requests == nil || requestReads < 4, Date() < freshReadDeadline { try? await Task.sleep(for: .milliseconds(20)) }
        streamingServer.release(StubServer.reply("200 OK", #"{"permissionMode":"plan","requests":[]}"#), to: "/api/v1/requests?")
        let oldReadDeadline = Date().addingTimeInterval(5)
        while streamingPane.requestReadsInFlight > 0, Date() < oldReadDeadline { try? await Task.sleep(for: .milliseconds(20)) }
        check(requestReads == 4 && streamingPane.requests?.permissionMode == "default", "a request read from before the session left does not replace the one after it came back: \(streamingPane.requests?.permissionMode ?? "nil"), reads \(requestReads)")
        streamingModel.closePane(streamingPane)
        streamingServer.stop()

        var warmRequests: [String] = []
        var gapOnResume = false
        let warmServer = try! StubServer { line, _ in
            let request = line.components(separatedBy: "\r\n").first ?? line
            warmRequests.append(request)
            if request.contains("/api/v1/session-stream?") {
                if gapOnResume, request.contains("after=100") {
                    gapOnResume = false
                    return StubServer.reply("409 Conflict", #"{"error":{"code":"stream_gap","message":"gone"}}"#)
                }
                return "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n: connected\n\n"
            }
            if request.contains("/api/v1/session?") {
                let id = request.contains("id=W2") ? "W2" : "W1"
                return StubServer.reply("200 OK", pageJSON.replacingOccurrences(of: #""id":"D","surface""#, with: #""id":"\#(id)","surface""#))
            }
            return StubServer.reply("404 Not Found", "{}")
        }
        let warmPort = await warmServer.ready()
        let warmModel = AgenthailModel(connecting: false, api: AgenthailAPI(baseURL: URL(string: "http://127.0.0.1:\(warmPort)")!, token: "t", session: URLSession(configuration: .ephemeral)))
        func streamed(_ id: String) -> SessionState {
            var capabilities = Capabilities()
            capabilities.stream = true
            return SessionState(id: id, surface: "claude", name: id, alias: nil, status: "idle", lastActive: nil, queueCount: 0, open: true, current: true, currentReason: nil, capabilities: capabilities, readOnly: false, readOnlyReason: nil)
        }
        warmModel.snapshot = listing([streamed("W1"), streamed("W2")])
        let warmPane = warmModel.openPane()
        func waitForStream(_ id: String, from start: Int) async {
            let deadline = Date().addingTimeInterval(5)
            while !warmRequests[start...].contains(where: { $0.contains("/api/v1/session-stream?") && $0.contains("id=\(id)") }), Date() < deadline {
                try? await Task.sleep(for: .milliseconds(20))
            }
        }
        warmPane.select("W1")
        await waitForStream("W1", from: 0)
        warmPane.select("W2")
        await waitForStream("W2", from: 0)
        let beforeReturn = warmRequests.count
        warmPane.select("W1")
        await waitForStream("W1", from: beforeReturn)
        let returned = Array(warmRequests[beforeReturn...])
        check(!returned.contains { $0.contains("/api/v1/session?") }, "switching back to a cached session reads no page: \(returned)")
        check(returned.filter { $0.contains("/api/v1/session-stream?") }.count == 1 && returned.contains { $0.contains("/api/v1/session-stream?") && $0.contains("after=100") }, "it resumes its stream once, from the cached journal position: \(returned)")
        check(warmPane.timelineItems.map(\.id) == ["a", "b"], "the cached rows show at once: \(warmPane.timelineItems.map(\.id))")
        let staleDeadline = Date().addingTimeInterval(5)
        while warmPane.detailStale, Date() < staleDeadline { try? await Task.sleep(for: .milliseconds(20)) }
        check(!warmPane.detailStale, "a resumed stream marks the cached rows current")
        let commandsFrame = "id: 101\nevent: item\ndata: " + #"{"stream":"session","sessionId":"W1","seq":101,"type":"item","data":{"itemId":"","version":1,"op":"upsert","kind":"commands","ts":"2026-10-23T00:00:00Z","truncated":false,"commands":[{"name":"review","description":"Review a PR","argumentHint":"[pr]","insert":"/review"}],"unavailable":""}}"# + "\n\n"
        warmServer.push(commandsFrame, to: "id=W1")
        let commandsDeadline = Date().addingTimeInterval(5)
        while warmModel.store.commands["W1"] == nil, Date() < commandsDeadline { try? await Task.sleep(for: .milliseconds(20)) }
        check(warmModel.store.commands["W1"]?.commands.map(\.insert) == ["/review"] && warmModel.store.commands["W1"]?.unavailable == "", "a streamed command list replaces the session's commands: \(String(describing: warmModel.store.commands["W1"]))")
        check(warmPane.timelineItems.map(\.id) == ["a", "b"], "a command list adds no transcript row: \(warmPane.timelineItems.map(\.id))")

        func metadataReads(_ id: String) -> Int { warmRequests.filter { $0.contains("/api/v1/session-metadata?") && ($0.contains("id=\(id)&") || $0.hasSuffix("id=\(id) HTTP/1.1")) }.count }
        func awaitReads(_ id: String, above count: Int) async {
            let deadline = Date().addingTimeInterval(5)
            while metadataReads(id) <= count, Date() < deadline { try? await Task.sleep(for: .milliseconds(20)) }
        }
        var quiet = (metadataReads("W1"), metadataReads("W2"))
        var calm = false
        let settleDeadline = Date().addingTimeInterval(5)
        repeat {
            let seen = quiet
            try? await Task.sleep(for: .milliseconds(300))
            quiet = (metadataReads("W1"), metadataReads("W2"))
            if quiet == seen { calm = true; break }
        } while Date() < settleDeadline
        check(calm && quiet.0 > 0 && quiet.1 > 0, "both sessions' metadata reads stop arriving before the next check starts: \(quiet), quiet \(calm)")
        let beforeShowAll = warmRequests.count
        warmPane.showAllClaudeSubagents()
        warmPane.select("W2")
        await waitForStream("W2", from: beforeReturn)
        await awaitReads("W2", above: quiet.1)
        check(metadataReads("W2") > quiet.1, "the next session reads its metadata: \(metadataReads("W2"))")
        try? await Task.sleep(for: .milliseconds(300))
        let leftBehind = warmRequests[beforeShowAll...].filter { $0.contains("/api/v1/session-metadata?") && $0.contains("id=W1") && !$0.contains("subagents=all") }
        check(leftBehind.isEmpty, "a session left right after asking for every subagent never reads its metadata with the next session's subagent choice: \(leftBehind)")
        let beforeAll = warmRequests.count
        warmPane.select("W1")
        await waitForStream("W1", from: beforeAll)
        let allDeadline = Date().addingTimeInterval(5)
        while !warmRequests[beforeAll...].contains(where: { $0.contains("/api/v1/session-metadata?") && $0.contains("id=W1") }), Date() < allDeadline {
            try? await Task.sleep(for: .milliseconds(20))
        }
        let reopenedMetadata = warmRequests[beforeAll...].filter { $0.contains("/api/v1/session-metadata?") && $0.contains("id=W1") }
        check(warmPane.showsAllClaudeSubagents && !reopenedMetadata.isEmpty && reopenedMetadata.allSatisfy { $0.contains("subagents=all") }, "a cached session reopens listing every subagent it showed: \(reopenedMetadata)")

        warmPane.select("W2")
        await waitForStream("W2", from: beforeReturn)
        gapOnResume = true
        let beforeGap = warmRequests.count
        warmPane.select("W1")
        let gapDeadline = Date().addingTimeInterval(5)
        while warmRequests[beforeGap...].filter({ $0.contains("/api/v1/session-stream?") && $0.contains("id=W1") }).count < 2, Date() < gapDeadline {
            try? await Task.sleep(for: .milliseconds(20))
        }
        check(await settled(warmPane), "the pane settles after a cursor gap")
        let gapped = Array(warmRequests[beforeGap...])
        check(gapped.filter { $0.contains("/api/v1/session?") && $0.contains("id=W1") }.count == 1, "a cursor the journal no longer holds falls back to exactly one page read: \(gapped)")
        check(gapped.last { $0.contains("/api/v1/session-stream?") }?.contains("after=100") == true, "the stream restarts from the page's journal position: \(gapped)")
        warmModel.closePane(warmPane)
        warmServer.stop()

        let delivered = await model.reply("  answer from a notification  ", to: "D", connectionTimeout: .milliseconds(50))
        check(!delivered && model.draft(for: "D").text == "answer from a notification", "an undeliverable reply waits in the session's draft")
    }

    actor ReceivedSequences {
        private(set) var values: [UInt64] = []
        private(set) var finished = false
        func add(_ value: UInt64) { values.append(value) }
        func finish() { finished = true }
    }

    final class StubServer: @unchecked Sendable {
        private let listener: NWListener
        private var connections: [NWConnection] = []
        private var lines: [ObjectIdentifier: String] = [:]
        private var held: [NWConnection] = []
        static let hold = "HOLD"
        private var requests = 0

        init(respond: @escaping (String, Int) -> String?) throws {
            listener = try NWListener(using: .tcp, on: .any)
            listener.newConnectionHandler = { [self] connection in
                connections.append(connection)
                connection.start(queue: .main)
                read(connection, Data()) { [self] request in
                    requests += 1
                    lines[ObjectIdentifier(connection)] = request
                    guard let reply = respond(request, requests) else { return }
                    if reply == Self.hold { held.append(connection); return }
                    connection.send(content: Data(reply.utf8), completion: .contentProcessed { _ in })
                }
            }
        }

        /// Reads one request: the headers, then as much body as they declare.
        private func read(_ connection: NWConnection, _ received: Data, then handle: @escaping (String) -> Void) {
            connection.receive(minimumIncompleteLength: 1, maximumLength: 65536) { [self] data, _, complete, error in
                let all = received + (data ?? Data())
                let text = String(decoding: all, as: UTF8.self)
                if let end = text.range(of: "\r\n\r\n") {
                    let length = text[..<end.lowerBound].components(separatedBy: "\r\n")
                        .first { $0.lowercased().hasPrefix("content-length:") }
                        .flatMap { Int($0.split(separator: ":")[1].trimmingCharacters(in: .whitespaces)) } ?? 0
                    if text[end.upperBound...].utf8.count >= length || complete || error != nil { return handle(text) }
                } else if complete || error != nil {
                    return handle(text)
                }
                read(connection, all, then: handle)
            }
        }

        static func reply(_ status: String, _ body: String) -> String {
            "HTTP/1.1 \(status)\r\nContent-Type: application/json\r\nContent-Length: \(body.utf8.count)\r\nConnection: close\r\n\r\n\(body)"
        }

        func ready() async -> UInt16 {
            await withCheckedContinuation { continuation in
                listener.stateUpdateHandler = { [listener] state in
                    if case .ready = state { continuation.resume(returning: listener.port!.rawValue) }
                }
                listener.start(queue: .main)
            }
        }

        var heldCount: Int { held.count }

        func push(_ text: String, to path: String) {
            connections.filter { lines[ObjectIdentifier($0)]?.contains(path) == true }
                .forEach { $0.send(content: Data(text.utf8), completion: .contentProcessed { _ in }) }
        }

        func release(_ reply: String, to path: String? = nil) {
            guard let index = held.firstIndex(where: { path == nil || lines[ObjectIdentifier($0)]?.contains(path!) == true }) else { return }
            held.remove(at: index).send(content: Data(reply.utf8), completion: .contentProcessed { _ in })
        }

        func stop() {
            connections.forEach { $0.cancel() }
            listener.cancel()
        }
    }

    @MainActor
    private static func settled(_ pane: SessionPane) async -> Bool {
        await finished(Task { await pane.settle() })
    }

    private static func check(_ condition: Bool, _ message: String) {
        guard condition else {
            print("FAIL: \(message)")
            exit(1)
        }
    }
}
