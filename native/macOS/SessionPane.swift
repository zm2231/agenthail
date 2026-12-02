import Combine
import Foundation
import Observation
import os

@MainActor
@Observable
final class SessionPane: Identifiable {
    let id = UUID()
    let restoresSelection: Bool
    let rowMemory: TranscriptRowMemory
    let keptTranscripts = KeptTranscripts()
    unowned let model: AgenthailModel

    private(set) var selectedSessionID: String? {
        didSet {
            guard selectedSessionID != oldValue else { return }
            endOpenInterval("left")
            requestGeneration &+= 1
            requestsKey = nil
        }
    }
    private(set) var tabs = SessionTabs() {
        didSet {
            if restoresSelection, tabs != oldValue, let data = try? JSONEncoder().encode(tabs) {
                UserDefaults.standard.set(data, forKey: Self.tabsKey)
            }
            if tabsEnabled { syncNewSessionDraft() }
        }
    }
    private(set) var newSession: NewSessionDraft?
    private(set) var shownProjectID: String? {
        didSet { if shownProjectID != oldValue { model.dropUnusedScopes() } }
    }
    var archivedTab: SessionState? {
        didSet { if archivedTab?.id != oldValue?.id { archivedTabError = nil } }
    }
    private(set) var archivedTabError: String?
    private(set) var detail: SessionDetail? {
        didSet { live = nil }
    }
    let transcript = TranscriptFeed()
    @ObservationIgnored private var live: SessionDetail?
    private(set) var detailStale = false
    private(set) var detailRefreshFailed = false
    private(set) var removedSession: SessionState?
    private(set) var olderItems: [TimelineItem] = []
    private(set) var olderCursor: Int64?
    private(set) var loadingOlder = false
    private(set) var olderError: String?
    var inspectorVisible = true
    private(set) var inspectorDocks = true
    private(set) var inspectorOverlay = false
    private(set) var sidebarDocks = true
    private(set) var sidebarOverlay = false
    private(set) var sidebarHidden = false
    @ObservationIgnored private var fitted = false
    @ObservationIgnored private(set) var fittedWidth: CGFloat?
    var renamingSession: SessionState?
    var movingSession: SessionState?
    var adoptingSession: SessionState?
    var projectSheet: ProjectSheet?
    var messagingProject: ProjectState?
    var projectConfirmation: ProjectConfirmation?
    private(set) var forking = false
    private(set) var controlPending = false
    private(set) var requests: SessionRequests?
    private(set) var answeringRequest: String?
    private(set) var retiredAsks = RetiredAsks()
    var requestError: String?
    @ObservationIgnored private var requestsKey: String?
    private(set) var composerDraft = ComposerDraft() {
        didSet { observeDraft() }
    }
    private(set) var draftIsEmpty = true
    @ObservationIgnored private var draftObservation: AnyCancellable?
    var composer: String {
        get { composerDraft.text }
        set { composerDraft.text = newValue }
    }

    @ObservationIgnored private var selectedSnapshot: SessionState?
    @ObservationIgnored private var frozenOlderCursor: Int64?
    @ObservationIgnored private var sessionStreamTask: Task<Void, Never>?
    @ObservationIgnored private var sessionCursor: UInt64 = 0
    /// Rows streamed while a page read is in flight, latest mutation last, so
    /// a page read before some of them arrived can be brought up to date.
    @ObservationIgnored private(set) var streamedRows: [SessionStreamEvent] = []
    @ObservationIgnored private(set) var pageReadsInFlight = 0
    @ObservationIgnored private(set) var requestReadsInFlight = 0
    @ObservationIgnored private var requestGeneration = 0
    /// Streamed rows apply here as they arrive and reach `detail` at most once
    /// per `streamPublishInterval`, so a burst of rows renders once.
    @ObservationIgnored private(set) var unpublishedDetail: SessionDetail?
    @ObservationIgnored private var publishTask: Task<Void, Never>?
    static let streamPublishInterval: Duration = .milliseconds(100)
    @ObservationIgnored private var streamAwaitsCursor = false
    @ObservationIgnored private var streamUnsupported = false
    @ObservationIgnored private var detailReloadTask: Task<Void, Never>?
    @ObservationIgnored private var detailLoadTask: Task<Void, Never>?
    private static let signposter = OSSignposter(subsystem: "com.agenthail.app", category: "SessionOpen")
    @ObservationIgnored private var openInterval: (id: OSSignpostID, state: OSSignpostIntervalState)?
    private(set) var detailLoadError: String?
    @ObservationIgnored private var olderTask: Task<Void, Never>?
    @ObservationIgnored private var metadataTask: Task<Void, Never>?
    @ObservationIgnored private var metadata = MetadataOverlay()
    private(set) var modelCatalogNeeded = false
    @ObservationIgnored private var closed = false
    @ObservationIgnored private var detailReloadPending = false
    @ObservationIgnored private var detailReloadOwner: UUID?
    @ObservationIgnored private var selectionGeneration: UInt64 = 0
    @ObservationIgnored private var detailRequestGeneration: UInt64 = 0
    @ObservationIgnored private var detailAppliedGeneration: UInt64 = 0
    /// The last journal row the shown detail reflects, kept with it in the
    /// store; nil once a row could not be applied, until a page read.
    @ObservationIgnored private var appliedCursor: UInt64?

    /// Whether the inspector is on screen, docked or over the conversation.
    var inspectorShown: Bool { inspectorDocks ? inspectorVisible : inspectorOverlay }

    func toggleInspector() {
        if inspectorDocks { inspectorVisible.toggle() } else { inspectorOverlay.toggle() }
    }

    var sidebarOnScreen: Bool { sidebarShown || sidebarOverlay }

    func toggleSidebar() {
        if sidebarDocks && !pageFills { setSidebarHidden(!sidebarHidden) } else { sidebarOverlay.toggle() }
    }

    func setSidebarHidden(_ hidden: Bool) {
        guard hidden != sidebarHidden else { return }
        sidebarHidden = hidden
        sidebarOverlay = false
        if restoresSelection { UserDefaults.standard.set(hidden, forKey: Self.sidebarHiddenKey) }
    }

    func closeSidebarOverlay() {
        if sidebarOverlay { sidebarOverlay = false }
    }

    /// A window too narrow to dock a side column shows it over the
    /// conversation on request instead, and forgets that request once it
    /// can dock again. The inspector collapses first, then the sidebar.
    func fitWindow(width: CGFloat) {
        fittedWidth = width
        if !fitted {
            fitted = true
            inspectorVisible = width >= ColumnFit.inspectorOpens
        }
        let inspector = width >= ColumnFit.inspectorDocks
        if inspector != inspectorDocks {
            inspectorDocks = inspector
            inspectorOverlay = false
        }
        let sidebar = width >= ColumnFit.sidebarDocks
        if sidebar != sidebarDocks {
            sidebarDocks = sidebar
            sidebarOverlay = false
        }
        if restoresSelection {
            UserDefaults.standard.set(inspectorDocks, forKey: Self.inspectorDocksKey)
            UserDefaults.standard.set(sidebarDocks, forKey: Self.sidebarDocksKey)
        }
    }

    init(model: AgenthailModel, restoresSelection: Bool, rowMemory: TranscriptRowMemory? = nil) {
        self.model = model
        self.restoresSelection = restoresSelection
        self.rowMemory = rowMemory ?? TranscriptRowMemory()
        if restoresSelection, let data = UserDefaults.standard.data(forKey: Self.tabsKey), let saved = try? JSONDecoder().decode(SessionTabs.self, from: data) {
            tabs = saved
        }
        if restoresSelection {
            inspectorDocks = UserDefaults.standard.object(forKey: Self.inspectorDocksKey) as? Bool ?? true
            sidebarDocks = UserDefaults.standard.object(forKey: Self.sidebarDocksKey) as? Bool ?? true
            sidebarHidden = UserDefaults.standard.bool(forKey: Self.sidebarHiddenKey)
        }
        observeDraft()
    }

    /// Keeps a draft exactly while a New Session tab is open.
    private func syncNewSessionDraft() {
        if !tabs.tabs.contains(where: { $0.id == SessionTabs.newSession }) {
            newSession = nil
        } else if newSession == nil {
            newSession = NewSessionDraft(model: model, selected: selectedSession)
        }
    }

    private static let tabsKey = "sessionTabs"
    /// The window reopens at the size it closed at, so it reopens with the
    /// same columns docked: docked columns' minimum widths would otherwise
    /// force a window that closed narrow to open wide.
    static let inspectorDocksKey = "inspectorDocks"
    static let sidebarDocksKey = "sidebarDocks"
    static let sidebarHiddenKey = "sidebarHidden"

    var tabsEnabled: Bool { restoresSelection && model.interface.config.tabs }

    private func observeDraft() {
        draftObservation = composerDraft.$text.combineLatest(composerDraft.$attachments)
            .map { ComposerAttachments.isEmpty(text: $0, attachments: $1) }
            .removeDuplicates()
            .sink { [weak self] empty in
                guard let self, self.draftIsEmpty != empty else { return }
                self.draftIsEmpty = empty
            }
    }

    var selectedSession: SessionState? { model.session(selectedSessionID) }
    var displayedSession: SessionState? { shownProjectID == nil ? selectedSession ?? removedSession : nil }

    private(set) var scope = PaneScope.all {
        didSet {
            if scope != oldValue { model.dropUnusedScopes() }
            if shownExtensionEntryID == nil { pageFills = false }
        }
    }
    var pageFills = false
    var sidebarShown: Bool { sidebarDocks && !sidebarHidden && !pageFills }
    @ObservationIgnored private var scopeArchived = false
    var selectedDecisionID: String?

    var showsInbox: Bool { scope == .inbox }
    private var holdsPage: Bool { shownProjectID != nil || scope.holdsPage }

    func showInbox() {
        guard !closed else { return }
        clearSelection()
        shownProjectID = nil
        scope = .inbox
    }

    var shownExtensionEntryID: String? {
        if case .extensionEntry(let id) = scope { return id }
        return nil
    }

    func showExtensions() {
        guard !closed else { return }
        clearSelection()
        shownProjectID = nil
        scope = .extensions
    }

    func showExtension(_ entryID: String) {
        guard !closed else { return }
        clearSelection()
        shownProjectID = nil
        scope = .extensionEntry(entryID)
    }

    func showScope(project id: String) {
        showProject(id)
        guard !closed else { return }
        scopeArchived = model.projects.contains { $0.id == id && $0.archived == true }
        scope = .project(id)
    }

    private func dropMissingScope() {
        guard let id = scope.projectID else { return }
        if PaneScope.holds(id, in: model.projects, wasArchived: scopeArchived) {
            scopeArchived = model.projects.contains { $0.id == id && $0.archived == true }
            return
        }
        scope = .all
        if shownProjectID == id { shownProjectID = nil }
    }

    func answerDecision(_ request: SessionRequest, in sessionID: String, decision: RequestDecision) async -> DecisionAnswer {
        let answer = await model.answerDecision(request, sessionID: sessionID, decision: decision)
        let failure: RequestAnswerFailure? = if case .failed(let failure) = answer { failure } else { nil }
        if RequestAnswerFailure.retires(request, failure: failure) {
            retiredAsks.retire(request.id, in: sessionID, receipt: failure == nil ? AnswerReceipt(request, decision) : nil)
        }
        if answer == .answered || failure?.dropsCard == true { model.decisionFeed.answered(request, in: sessionID) }
        model.decisionFeed.refresh()
        return answer
    }

    func showAll() {
        guard scope != .all || shownProjectID != nil else { return }
        scope = .all
        shownProjectID = nil
        if tabsEnabled { showActiveTab() }
    }

    func showProject(_ id: String) {
        guard !closed else { return }
        clearSelection()
        if scope.projectID != id { scope = .all }
        shownProjectID = id
    }
    var timelineItems: [TimelineItem] {
        _ = transcript.revision
        return olderItems + ((live ?? detail)?.timeline?.items ?? [])
    }

    func select(_ id: String) {
        let id = model.resolveSessionID(id)
        if tabsEnabled, !closed {
            leaveNewSession(for: id)
            let session = model.session(id)
            let added = !tabs.tabs.contains { $0.id == id }
            changeTabs {
                $0.open(id)
                $0.name(id, alias: session?.alias, name: session?.name)
            }
            if added { fitTabs() }
        } else {
            newSession = nil
        }
        show(id)
    }

    @ObservationIgnored var tabCapacity = Int.max {
        didSet { if tabCapacity != oldValue { fitTabs() } }
    }
    private(set) var closedTab: ClosedTab?
    @ObservationIgnored private var closedTabClear: Task<Void, Never>?

    private var newSessionIsEmpty: Bool { newSession?.untouched ?? true }

    private func leaveNewSession(for next: String) {
        guard next != SessionTabs.newSession, tabs.active == SessionTabs.newSession, newSessionIsEmpty else { return }
        changeTabs { $0.close(SessionTabs.newSession) }
    }

    func holdsTab(_ id: String) -> Bool {
        if id == SessionTabs.newSession { return !newSessionIsEmpty }
        return model.hasDraft(id) || model.sessionAttention[id] != nil || model.session(id)?.isPinned == true
    }

    private func fitTabs() {
        guard tabsEnabled, !closed else { return }
        let before = tabs.tabs
        var shut: [String] = []
        changeTabs { shut = $0.fit(capacity: tabCapacity, holds: holdsTab) }
        guard let last = shut.last else { return }
        let titles = shut.reversed().map { id in
            let stored = before.first { $0.id == id }
            return model.session(id).map { model.title(of: $0) }
                ?? stored.map { SessionTabs.title(alias: $0.alias, name: $0.name, id: id, label: "alias") } ?? "Untitled conversation"
        }
        closedTab = ClosedTab(id: last, titles: titles + (closedTab?.titles ?? []))
        closedTabClear?.cancel()
        closedTabClear = Task { [weak self] in
            try? await Task.sleep(for: .seconds(6))
            guard !Task.isCancelled else { return }
            self?.closedTab = nil
        }
    }

    func reopenClosedTab() {
        guard let closedTab else { return }
        self.closedTab = nil
        select(closedTab.id)
    }

    private func changeTabs(_ change: (inout SessionTabs) -> Void) {
        var next = tabs
        change(&next)
        if next != tabs { tabs = next }
    }

    /// Shows New Session: with tabs, in its own tab, opened once.
    func openNewSession(message: String? = nil) {
        guard !closed else { return }
        if scope.holdsPage { scope = .all }
        shownProjectID = nil
        let fresh = newSession == nil
        if fresh { newSession = NewSessionDraft(model: model, selected: selectedSession) }
        if fresh, let project = model.projects.first(where: { $0.id == scope.projectID }), let checkout = PaneScope.newSessionCheckout(project) {
            newSession?.place(host: ProjectMenu.host(of: checkout), folder: checkout.rootPath, byDefault: true)
        }
        if tabsEnabled {
            let added = !tabs.tabs.contains { $0.id == SessionTabs.newSession }
            changeTabs { $0.open(SessionTabs.newSession) }
            if added { fitTabs() }
        }
        if let message { newSession?.take(message) }
        clearSelection()
    }

    func openNewSession(host: String?, folder: String) {
        openNewSession()
        newSession?.place(host: host, folder: folder)
    }

    func changeProject(_ change: @escaping (_ replace: Bool) async -> ProjectChange) {
        Task { settle(await change(false)) { await change(true) } }
    }

    func settle(_ change: ProjectChange, replace: @escaping () async -> ProjectChange) {
        if case .confirmReplace(let message) = change {
            projectConfirmation = ProjectConfirmation(message: message, action: "Replace") { await replace() }
        } else {
            model.operationError = change.error
        }
    }

    func confirm(_ confirmation: ProjectConfirmation) {
        Task { settle(await confirmation.run()) { await confirmation.run() } }
    }

    /// Shows a session started from New Session, in the tab New Session
    /// was in.
    func showStarted(_ id: String) {
        let id = model.resolveSessionID(id)
        let shared = newSession?.takeHeld() ?? []
        if tabsEnabled, !closed {
            let session = model.session(id)
            changeTabs {
                $0.replace(SessionTabs.newSession, with: id)
                $0.name(id, alias: session?.alias, name: session?.name)
            }
        } else {
            newSession = nil
        }
        show(id)
        guard !shared.isEmpty, !closed else { return }
        guard tabsEnabled else {
            shared.forEach { openNewSession(message: $0) }
            return
        }
        let draft = NewSessionDraft(model: model, selected: selectedSession)
        shared.forEach(draft.take)
        newSession = draft
        changeTabs { $0.add(SessionTabs.newSession) }
        fitTabs()
    }

    func activateTab(_ id: String) {
        leaveNewSession(for: id)
        changeTabs { $0.activate(id) }
        showActiveTab()
    }

    func closeTab(_ id: String) {
        let wasActive = tabs.active == id
        changeTabs { $0.close(id) }
        if wasActive && !holdsPage { showActiveTab() }
    }

    /// Unarchives a session whose tab closed when it was archived, and opens
    /// its tab again. On failure the notice stays, with the reason.
    func unarchiveTab(_ session: SessionState) async {
        if archivedTab?.id == session.id { archivedTabError = nil }
        var unarchived = false
        if model.api != nil { unarchived = await model.performNow(action: "session-unarchive", sessionID: session.id) }
        if unarchived {
            if archivedTab?.id == session.id { archivedTab = nil }
            select(session.id)
        } else if archivedTab == nil || archivedTab?.id == session.id {
            archivedTab = session
            archivedTabError = model.api == nil ? "Agenthail isn't connected, so the session stays archived." : model.operationError ?? "The session couldn't be unarchived."
        }
    }

    func closeOtherTabs(_ id: String) {
        changeTabs { $0.closeOthers(id) }
        if !holdsPage { showActiveTab() }
    }

    func stepTab(_ offset: Int) {
        guard let next = tabs.neighbour(offset) else { return }
        leaveNewSession(for: next)
        changeTabs { $0.activate(next) }
        showActiveTab()
    }

    private func showActiveTab() {
        guard let active = tabs.active, active != SessionTabs.newSession else {
            openNewSession()
            return
        }
        show(active)
    }

    private func clearSelection() {
        guard selectedSessionID != nil || removedSession != nil else { return }
        keptTranscripts.freeze(self)
        sessionStreamTask?.cancel()
        detailReloadTask?.cancel()
        detailReloadTask = nil
        detailReloadPending = false
        removedSession = nil
        selectedSnapshot = nil
        detail = nil
        detailStale = false
        composerDraft = ComposerDraft()
        selectedSessionID = nil
    }

    /// Marks a session open in Instruments, from the switch until the
    /// daemon's first page for it is shown (`loaded`), its stream resumes from
    /// the cached position (`resumed`), the selection moves
    /// off it (`left`), it is removed (`removed`), the pane closes
    /// (`closed`), or it is shown again (`superseded`).
    private func beginOpenInterval(cached: Bool) {
        endOpenInterval("superseded")
        let id = Self.signposter.makeSignpostID()
        openInterval = (id, Self.signposter.beginInterval("Session open", id: id, "cached \(cached)"))
    }

    private func endOpenInterval(_ outcome: String) {
        guard let openInterval else { return }
        Self.signposter.endInterval("Session open", openInterval.state, "\(outcome, privacy: .public)")
        self.openInterval = nil
    }

    private func reconcileTabs(_ sessions: [SessionState]) {
        if tabs.tabs.isEmpty, let selected = selectedSessionID {
            changeTabs { $0.open(selected) }
        }
        let byID = Dictionary(sessions.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        var dropped: [String] = []
        changeTabs {
            dropped = $0.reconcile(resolve: model.resolveSessionID) { id in
                id == SessionTabs.newSession || byID[id].map { $0.archived != true } == true
            }
            for tab in $0.tabs {
                if let session = byID[tab.id] { $0.name(tab.id, alias: session.alias, name: session.name) }
            }
        }
        if let archived = dropped.lazy.compactMap({ byID[self.model.resolveSessionID($0)] }).first(where: { $0.archived == true }) {
            archivedTab = archived
        }
        let shown = tabs.active == SessionTabs.newSession ? nil : tabs.active
        guard !holdsPage else { return }
        if shown != selectedSessionID || shown == nil && newSession == nil { showActiveTab() }
    }

    private func show(_ id: String) {
        guard !closed else { return }
        shownProjectID = nil
        if scope.holdsPage || (scope.projectID != nil && model.session(id)?.project?.id != scope.projectID) { scope = .all }
        guard id != selectedSessionID || detail == nil else { return }
        if id != selectedSessionID { keptTranscripts.freeze(self) }
        removedSession = nil
        selectedSnapshot = model.knownSessions.first { $0.id == id }
        if let selectedSnapshot { model.pin(selectedSnapshot) }
        frozenOlderCursor = nil
        composerDraft = model.draft(for: id)
        selectedSessionID = id
        model.markSeen(id)
        let warm = model.store.open(id)
        olderItems = warm?.older ?? []
        olderCursor = warm?.olderCursor
        olderError = nil
        if requestError != nil { requestError = nil }
        streamedRows = []
        selectionGeneration &+= 1
        detailAppliedGeneration = detailRequestGeneration
        if restoresSelection { UserDefaults.standard.set(id, forKey: "lastSelectedSessionID") }
        dropUnpublishedDetail()
        detail = warm.map { SessionStore.live($0.detail, selectedSnapshot) }
        appliedCursor = warm?.cursor
        detailStale = detail != nil
        beginOpenInterval(cached: detail != nil)
        detailRefreshFailed = false
        detailLoadError = nil
        detailReloadPending = false
        detailReloadTask?.cancel()
        detailReloadTask = nil
        metadata = MetadataOverlay(seed: detail, allClaudeSubagents: warm?.allClaudeSubagents ?? false)
        if let cursor = appliedCursor, selectedSnapshot?.capabilities.stream == true {
            detailLoadTask?.cancel()
            streamAwaitsCursor = false
            streamUnsupported = false
            startSessionStream(id, after: cursor)
        } else {
            awaitStreamCursor()
            startDetailLoad(id)
        }
        startMetadataLoad(id)
        loadCommands(id)
    }

    func frozenTranscript() -> SessionPane {
        let copy = SessionPane(model: model, restoresSelection: false, rowMemory: rowMemory)
        copy.closed = true
        copy.selectedSessionID = selectedSessionID
        copy.removedSession = removedSession
        copy.detail = live ?? detail
        copy.olderItems = olderItems
        copy.olderCursor = olderCursor
        copy.loadingOlder = loadingOlder
        copy.olderError = olderError
        copy.detailStale = detailStale
        copy.detailRefreshFailed = detailRefreshFailed
        copy.detailLoadError = detailLoadError
        copy.inspectorVisible = inspectorVisible
        copy.inspectorDocks = inspectorDocks
        copy.inspectorOverlay = inspectorOverlay
        return copy
    }

    func close() {
        closed = true
        keptTranscripts.removeAll()
        endOpenInterval("closed")
        streamAwaitsCursor = false
        sessionStreamTask?.cancel()
        detailReloadTask?.cancel()
        detailLoadTask?.cancel()
        olderTask?.cancel()
        metadataTask?.cancel()
        dropUnpublishedDetail()
        sessionStreamTask = nil
        detailReloadTask = nil
        detailLoadTask = nil
        olderTask = nil
        selectionGeneration &+= 1
        detailAppliedGeneration = detailRequestGeneration
    }

    @discardableResult
    func loadSession(_ id: String) async -> Bool {
        guard !closed, let api = model.api else { return false }
        detailRequestGeneration &+= 1
        let generation = detailRequestGeneration
        pageReadsInFlight += 1
        defer {
            pageReadsInFlight -= 1
            if pageReadsInFlight == 0 { streamedRows = [] }
        }
        do {
            let loaded = try await api.sessionDetail(id: id, includeTimeline: true, waitForCatchUp: false)
            guard sessionLoadIsCurrent(id, selectedID: selectedSessionID), generation > detailAppliedGeneration, removedSession?.id != id else { return true }
            detailAppliedGeneration = generation
            let shown = unpublishedDetail ?? live ?? detail
            let previous = shown?.session.id == id ? shown?.timeline : nil
            let fresh = Set(loaded.timeline?.items.map(\.id) ?? [])
            if let previous, let shared = previous.items.firstIndex(where: { fresh.contains($0.id) }) {
                // Only rows before the page's start fell off it; later rows it lacks are newer than it.
                if olderItems.isEmpty { olderCursor = previous.nextBefore }
                let retained = fresh.union(olderItems.map(\.id))
                olderItems += previous.items[..<shared].filter { !retained.contains($0.id) }
            } else if olderItems.isEmpty || previous?.items.isEmpty == false {
                olderItems = []
                olderCursor = loaded.timeline?.nextBefore
            }
            metadata.absorb(context: loaded.context, goal: loaded.goal, model: loaded.model, models: loaded.models, turnSettings: loaded.turnSettings, compactSettings: loaded.compactSettings)
            var merged = metadata.apply(to: loaded)
            let pageSeq = loaded.journalSeq ?? 0
            var older = olderItems
            appliedCursor = loaded.journalSeq
            for row in streamedRows where row.seq > pageSeq {
                merged = Self.applying(row, to: merged, older: &older) ?? merged
                if appliedCursor != nil { appliedCursor = max(appliedCursor ?? 0, row.seq) }
            }
            if older != olderItems { olderItems = older }
            dropUnpublishedDetail()
            detail = merged
            endOpenInterval("loaded")
            detailStale = false
            detailRefreshFailed = false
            model.detailLoaded(warm(merged), for: id)
            detailLoadError = nil
            if streamAwaitsCursor {
                streamAwaitsCursor = false
                startSessionStream(id, after: loaded.journalSeq ?? 0)
            }
            return true
        } catch {
            guard !closed, sessionLoadIsCurrent(id, selectedID: selectedSessionID), removedSession?.id != id, !error.isCancellation else { return true }
            detailLoadError = AgenthailAPIError.userMessage(error)
            if let openInterval { Self.signposter.emitEvent("Session open failed", id: openInterval.id) }
            if detail?.session.id == id {
                detailStale = true
                detailRefreshFailed = true
            }
            return false
        }
    }

    func loadOlder() async {
        guard !closed, olderTask == nil else { return }
        let task = Task { await fetchOlder() }
        olderTask = task
        await task.value
        olderTask = nil
    }

    private func fetchOlder() async {
        guard let api = model.api, let id = selectedSessionID, !detailStale, let cursor = olderCursor, cursor > 0, !loadingOlder else { return }
        let selection = selectionGeneration
        loadingOlder = true
        defer { loadingOlder = false }
        do {
            var next: Int64? = cursor
            for _ in 0..<8 {
                guard let before = next, before > 0 else { break }
                let page = try await api.sessionDetail(id: id, includeTimeline: true, timelineBefore: before, waitForCatchUp: false)
                guard selectionGeneration == selection else { return }
                guard let timeline = page.timeline, timeline.unavailableReason == nil else {
                    olderError = page.timeline?.unavailableReason ?? "Older activity is unavailable."
                    return
                }
                let known = Set(timelineItems.map(\.id))
                let fresh = timeline.items.filter { !known.contains($0.id) }
                olderItems = fresh + olderItems
                next = timeline.nextBefore
                olderCursor = next
                model.store.update(id) {
                    $0.older = olderItems
                    $0.olderCursor = next
                }
                if !fresh.isEmpty { break }
            }
            olderError = nil
        } catch {
            guard selectionGeneration == selection, !error.isCancellation else { return }
            if case AgenthailAPIError.historyGap = error { olderCursor = nil }
            olderError = AgenthailAPIError.userMessage(error)
        }
    }

    func reconcile() {
        guard !closed, model.snapshot != nil else { return }
        dropMissingScope()
        let sessions = model.knownSessions
        if tabsEnabled {
            reconcileTabs(sessions)
        }
        guard !holdsPage else { return }
        if let selected = selectedSessionID, model.resolveSessionID(selected) != selected {
            show(model.resolveSessionID(selected))
            return
        }
        if let selected = selectedSessionID {
            if let live = sessions.first(where: { $0.id == selected }) {
                selectedSnapshot = live
                if streamUnsupported, live.capabilities.stream, removedSession == nil {
                    awaitStreamCursor()
                    startDetailLoad(selected)
                }
                if removedSession != nil {
                    removedSession = nil
                    olderCursor = frozenOlderCursor
                    frozenOlderCursor = nil
                    awaitStreamCursor()
                    startDetailLoad(selected)
                    startMetadataLoad(selected)
                    Task { await syncRequests(for: live) }
                }
            } else if removedSession?.id != selected, selectedSnapshot?.id == selected {
                removedSession = selectedSnapshot
                freezeRemovedSession()
            }
            if removedSession != nil || sessions.contains(where: { $0.id == selected }) { return }
        }
        guard restoresSelection, !tabsEnabled, newSession == nil else { return }
        let next = reconciledSelection(selected: (selectedSessionID ?? UserDefaults.standard.string(forKey: "lastSelectedSessionID")).map(model.resolveSessionID), sessions: sessions)
        guard next != selectedSessionID else {
            if next == nil { openNewSession() }
            return
        }
        keptTranscripts.freeze(self)
        sessionStreamTask?.cancel()
        detailReloadTask?.cancel()
        detailReloadTask = nil
        detailReloadPending = false
        dropUnpublishedDetail()
        detail = nil
        detailStale = false
        composerDraft = ComposerDraft()
        selectedSessionID = nil
        if let next { show(next) } else { openNewSession() }
    }

    func closeRemovedSession() {
        guard removedSession != nil else { return }
        keptTranscripts.freeze(self)
        removedSession = nil
        selectedSnapshot = nil
        frozenOlderCursor = nil
        composerDraft = ComposerDraft()
        sessionStreamTask?.cancel()
        dropUnpublishedDetail()
        detail = nil
        detailStale = false
        selectedSessionID = nil
        if restoresSelection { UserDefaults.standard.removeObject(forKey: "lastSelectedSessionID") }
        reconcile()
    }

    func sessionChanged(_ id: String) {
        scheduleDetailReload(id)
    }

    func changeModel(to modelID: String) {
        changeTurnSetting(TurnSetting.model, to: modelID)
    }

    func changeTurnSetting(_ key: String, to value: String) {
        guard let sessionID = selectedSessionID, !controlPending, removedSession == nil else { return }
        controlPending = true
        Task {
            let succeeded = await model.setTurnSetting(key, to: value, sessionID: sessionID)
            controlPending = false
            guard succeeded, !closed, selectedSessionID == sessionID, removedSession == nil else { return }
            startMetadataLoad(sessionID)
            if key == TurnSetting.mode { await fetchRequests(sessionID, key: requestsKey) }
        }
    }

    func compactContext() {
        guard let sessionID = selectedSessionID else { return }
        runControl(action: "compact", sessionID: sessionID)
    }

    /// Resumes a session a usage limit stopped now, or keeps it stopped.
    func resumeAfterLimit(_ resume: Bool) {
        guard let sessionID = selectedSessionID else { return }
        runControl(action: resume ? "limit-resume" : "limit-resume-cancel", sessionID: sessionID)
    }

    func moveAfterLimit(to root: String) {
        guard let sessionID = selectedSessionID, !controlPending, removedSession == nil else { return }
        controlPending = true
        Task {
            let succeeded = await model.moveToAccount(sessionID: sessionID, root: root)
            controlPending = false
            if succeeded, !closed, selectedSessionID == sessionID, removedSession == nil { startMetadataLoad(sessionID) }
        }
    }

    private func runControl(action: String, sessionID: String) {
        guard !controlPending, removedSession == nil else { return }
        controlPending = true
        Task {
            let succeeded = await model.performNow(action: action, sessionID: sessionID)
            controlPending = false
            if succeeded, !closed, selectedSessionID == sessionID, removedSession == nil { startMetadataLoad(sessionID) }
        }
    }

    func submit(busyDelivery: String?) {
        guard let sessionID = selectedSessionID, removedSession == nil else { return }
        if composerDraft.attachments.isEmpty, let session = selectedSession {
            let input = SlashInput(PastedTextStore.shared.expand(composer), available: SlashCommand.available(capabilities: session.capabilities, working: session.isWorking, waitingOnYou: session.isWaitingOnYou))
            if let problem = input.problem {
                model.operationError = problem
                return
            }
            if case let .command(command, argument) = input {
                composer = ""
                run(command, argument: argument, sessionID: sessionID)
                return
            }
        }
        let codex = selectedSession?.surface == "codex"
        if codex, let problem = composerDraft.turnOptionsProblem {
            model.operationError = problem
            return
        }
        let text = PastedTextStore.shared.expand(composer)
        let attachments = composerDraft.attachments
        composer = ""
        composerDraft.attachments = []
        model.send(text, attachments: attachments, to: sessionID, busyDelivery: busyDelivery, turnOptions: codex ? composerDraft.turnOptions : nil)
        composerDraft.recordSending(text)
        composerDraft.restoreStashAfterSend()
    }

    private func run(_ command: SlashCommand, argument: String, sessionID: String) {
        model.operationError = nil
        switch command {
        case .name:
            if let problem = SessionHandle.problem(with: argument) {
                model.operationError = problem
                composer = command.token + " " + argument
                return
            }
            Task {
                if let failure = await model.rename(sessionID, to: SessionHandle.normalized(argument)) { model.operationError = failure }
            }
        case .compact: compactContext()
        case .stop: interrupt()
        case .steer: model.send(argument, to: sessionID, busyDelivery: "steer")
        case .model: changeModel(to: resolvedModelID(argument))
        case .goal: model.perform(action: "goal-set", sessionID: sessionID, message: argument)
        }
    }

    func resolvedModelID(_ query: String) -> String {
        let options = detail?.modelOptions() ?? []
        return options.first { $0.id.caseInsensitiveCompare(query) == .orderedSame || $0.displayName.caseInsensitiveCompare(query) == .orderedSame }?.id ?? query
    }

    func forkAgain(_ session: SessionState) {
        model.actionKeys.abandon(.fork(session.id))
        fork(session)
    }

    func fork(_ session: SessionState, before prompt: PromptItem? = nil) {
        guard !forking, removedSession == nil, SessionOperationAvailability.fork(session) else { return }
        forking = true
        Task { await forkNow(session, before: prompt) }
    }

    func forkNow(_ session: SessionState, before prompt: PromptItem? = nil) async {
        defer { forking = false }
        guard let api = model.api else {
            model.operationError = "Agenthail isn't connected."
            return
        }
        model.pendingForks.remove(session.id)
        do {
            let forked = try await api.forkSession(id: session.id, before: prompt?.turnId, keys: model.actionKeys)
            model.operationError = nil
            if let prompt { model.draft(for: forked.id).restore(prompt.text) }
            await model.openCreatedSession(forked.id, in: closed ? nil : self)
        } catch AgenthailAPIError.outcomeUnknown {
            model.operationError = nil
            model.pendingForks.insert(session.id)
        } catch {
            model.showFailure(error)
        }
    }

    static func stopAvailable(_ session: SessionState?, removed: Bool, draftEmpty: Bool) -> Bool {
        guard let session, !removed, !session.isReadOnly, session.isWorking else { return false }
        return draftEmpty
    }

    var canStop: Bool { Self.stopAvailable(displayedSession, removed: removedSession != nil, draftEmpty: draftIsEmpty) }

    func interrupt() {
        guard let sessionID = selectedSessionID, removedSession == nil else { return }
        model.perform(action: "interrupt", sessionID: sessionID)
    }

    private func freezeRemovedSession() {
        endOpenInterval("removed")
        streamAwaitsCursor = false
        sessionStreamTask?.cancel()
        dropUnpublishedDetail()
        metadataTask?.cancel()
        detailLoadTask?.cancel()
        detailLoadTask = nil
        requestsKey = nil
        requestGeneration &+= 1
        detailReloadTask?.cancel()
        detailReloadTask = nil
        detailReloadPending = false
        detailAppliedGeneration = detailRequestGeneration
        selectionGeneration &+= 1
        frozenOlderCursor = olderCursor
        olderCursor = nil
        detailStale = false
        detailRefreshFailed = false
    }

    private func startMetadataLoad(_ id: String) {
        metadataTask?.cancel()
        metadata.metadataRequested()
        modelCatalogNeeded = false
        guard !closed, let api = model.api else { return }
        let selection = selectionGeneration
        let allSubagents = metadata.allClaudeSubagents
        metadataTask = Task {
            guard !Task.isCancelled else { return }
            let loaded = try? await api.sessionMetadata(id: id, allSubagents: allSubagents)
            guard !Task.isCancelled, !closed, selectionGeneration == selection, selectedSessionID == id, removedSession == nil else { return }
            if let loaded { metadata.absorb(loaded) } else { metadata.metadataFailed() }
            modelCatalogNeeded = metadata.needsModelCatalog
            applyMetadata(to: id)
        }
    }

    var showsAllClaudeSubagents: Bool { metadata.allClaudeSubagents }

    func showAllClaudeSubagents() {
        guard let id = selectedSessionID else { return }
        metadata.showAllClaudeSubagents()
        model.store.update(id) { $0.allClaudeSubagents = true }
        startMetadataLoad(id)
    }

    private func loadCommands(_ id: String) {
        guard let api = model.api, let read = model.store.beginCommandsRead(id) else { return }
        Task { [store = model.store] in
            do {
                store.commandsRead(try await api.sessionCommands(id: id), for: id, read: read)
            } catch {
                store.commandsRead(nil, for: id, read: read, retry: !(error is CancellationError) && !Self.isOlderHost(error))
            }
        }
    }

    private static func isOlderHost(_ error: Error) -> Bool {
        if case AgenthailAPIError.olderHost = error { return true }
        return false
    }

    private func applyMetadata(to id: String) {
        guard let current = unpublishedDetail ?? live ?? detail, current.session.id == id else { return }
        let merged = metadata.apply(to: current)
        dropUnpublishedDetail()
        detail = merged
        model.store.update(id) { $0.detail = merged }
    }

    func settle() async {
        while true {
            let open = Set([detailLoadTask, detailReloadTask, olderTask, metadataTask, publishTask].compactMap { $0 })
            for task in open { await task.value }
            await Task.yield()
            let now = Set([detailLoadTask, detailReloadTask, olderTask, metadataTask, publishTask].compactMap { $0 })
            if now.isSubset(of: open), pageReadsInFlight == 0, requestReadsInFlight == 0 { return }
        }
    }

    func settleRetiredAsks(_ session: SessionState) {
        if retiredAsks.settles(session) { retiredAsks.settle(session) }
    }

    func syncRequests(for session: SessionState) async {
        settleRetiredAsks(session)
        guard selectedSessionID == session.id else { return }
        guard RequestSync.lists(session) else {
            if requests != nil { requests = nil }
            requestsKey = nil
            requestGeneration &+= 1
            if requestError != nil { requestError = nil }
            return
        }
        let key = RequestSync.cacheKey(session)
        guard requestsKey != key else { return }
        if requestsKey?.hasPrefix(session.id + "|") != true, requests != nil { requests = nil }
        requestsKey = key
        await fetchRequests(session.id, key: key)
    }

    private func fetchRequests(_ id: String, key: String?) async {
        guard let api = model.api, selectedSessionID == id else { return }
        requestReadsInFlight += 1
        requestGeneration &+= 1
        let generation = requestGeneration
        // The view's task restarts whenever the session changes; the load it started still lands.
        await Task {
            defer { requestReadsInFlight -= 1 }
            do {
                let loaded = try await api.requests(sessionID: id)
                guard requestGeneration == generation, selectedSessionID == id, requestsKey == key, removedSession == nil else { return }
                if requests != loaded { requests = loaded }
                if requestError != nil { requestError = nil }
            } catch {
                guard requestGeneration == generation, selectedSessionID == id, removedSession == nil else { return }
                requestsKey = nil
                guard !error.isCancellation else { return }
                requestError = error.localizedDescription
            }
        }.value
    }

    func respond(to request: SessionRequest, decision: RequestDecision) async {
        guard let api = model.api, let id = selectedSessionID, answeringRequest == nil else { return }
        answeringRequest = request.id
        defer { answeringRequest = nil }
        var failure: RequestAnswerFailure?
        do {
            _ = try await api.respond(sessionID: id, requestID: request.id, decision: decision)
            if requestError != nil { requestError = nil }
            if decision.choices == [FailedSendAsk.delete] { model.outbox.deleted(ask: request.id) }
        } catch {
            failure = RequestAnswerFailure(error)
            if failure?.dropsCard == true { requests = requests?.removing(request.id) }
        }
        if RequestAnswerFailure.retires(request, failure: failure) {
            retiredAsks.retire(request.id, in: id, receipt: failure == nil ? AnswerReceipt(request, decision) : nil)
        }
        await fetchRequests(id, key: requestsKey)
        if let failure { requestError = failure.message }
        await loadSession(id)
    }

    func withdraw(_ request: SessionRequest) async {
        guard let api = model.api, let id = selectedSessionID, answeringRequest == nil else { return }
        answeringRequest = request.id
        defer { answeringRequest = nil }
        do {
            try await api.withdrawRequest(sessionID: id, requestID: request.id)
            if requestError != nil { requestError = nil }
        } catch AgenthailAPIError.requestStale {
            requests = requests?.removing(request.id)
            requestError = "That request was already answered or has expired."
        } catch {
            requestError = error.localizedDescription
        }
        await fetchRequests(id, key: requestsKey)
        await loadSession(id)
    }

    func reloadDetail() {
        if let selectedSessionID { scheduleDetailReload(selectedSessionID) }
    }

    private func startDetailLoad(_ id: String) {
        detailLoadTask?.cancel()
        detailLoadTask = Task {
            let backoff = EventRetryBackoff()
            while !Task.isCancelled, !closed, selectedSessionID == id {
                if await loadSession(id) { return }
                try? await Task.sleep(for: .seconds(backoff.nextDelay()))
            }
        }
    }

    private func scheduleDetailReload(_ id: String) {
        guard !closed, selectedSessionID == id, removedSession == nil else { return }
        detailReloadPending = true
        guard detailReloadTask == nil else { return }
        let owner = UUID()
        detailReloadOwner = owner
        detailReloadTask = Task {
            defer {
                if detailReloadOwner == owner { detailReloadTask = nil }
            }
            while detailReloadPending, !Task.isCancelled, selectedSessionID == id {
                try? await Task.sleep(for: .milliseconds(250))
                guard !Task.isCancelled, selectedSessionID == id else { return }
                detailReloadPending = false
                await loadSession(id)
            }
        }
    }

    private func awaitStreamCursor() {
        sessionStreamTask?.cancel()
        sessionStreamTask = nil
        streamAwaitsCursor = true
        streamUnsupported = false
    }

    private func startSessionStream(_ id: String, after cursor: UInt64) {
        sessionStreamTask?.cancel()
        guard !closed else { return }
        sessionCursor = cursor
        sessionStreamTask = Task {
            let backoff = EventRetryBackoff()
            while !Task.isCancelled, selectedSessionID == id {
                guard let api = model.api else { return }
                do {
                    try await api.streamSession(id: id, after: sessionCursor, onConnected: { [weak self] in await self?.streamConnected(id) }, onEvent: { [weak self] event in
                        backoff.reset()
                        await self?.receiveSessionEvent(event)
                    })
                } catch {
                    if Task.isCancelled || selectedSessionID != id { return }
                    if case AgenthailAPIError.streamUnsupported = error, selectedSnapshot?.capabilities.stream != true {
                        // A session gains its stream once its transcript exists; reconcile restarts it then.
                        streamUnsupported = true
                        return
                    }
                    if case AgenthailAPIError.streamGap = error {
                        appliedCursor = nil
                        streamAwaitsCursor = true
                        startDetailLoad(id)
                        return
                    }
                    try? await Task.sleep(for: .seconds(backoff.nextDelay()))
                }
            }
        }
    }

    private func receiveSessionEvent(_ event: SessionStreamEvent) {
        guard event.stream == "session", event.sessionId == selectedSessionID else { return }
        sessionCursor = max(sessionCursor, event.seq)
        if event.data.kind == "commands" {
            model.store.commandsStreamed(RuntimeCommands(commands: event.data.commands ?? [], unavailable: event.data.unavailable ?? ""), for: event.sessionId)
            advanceAppliedCursor(event.seq)
            return
        }
        if event.data.kind == "context" || event.data.kind == "goal" {
            guard removedSession == nil else { return }
            if event.data.kind == "context" { metadata.stream(context: event.data.context) } else { metadata.stream(goal: event.data.goal) }
            applyMetadata(to: event.sessionId)
            applyStreamedRow(event)
            advanceAppliedCursor(event.seq)
            return
        }
        guard applyStreamedRow(event) else {
            appliedCursor = nil
            scheduleDetailReload(event.sessionId)
            return
        }
        advanceAppliedCursor(event.seq)
        // A finished turn reloads once, so exchanges and paging come from the daemon.
        if event.data.kind == "done" { scheduleDetailReload(event.sessionId) }
    }

    @discardableResult
    private func applyStreamedRow(_ event: SessionStreamEvent) -> Bool {
        // A row that leaves the earlier pages alone must not publish them, or
        // every row re-renders the window.
        var older = olderItems
        guard removedSession == nil, let current = unpublishedDetail ?? live ?? detail, current.session.id == event.sessionId,
              let updated = Self.applying(event, to: current, older: &older) else { return false }
        if older != olderItems { olderItems = older }
        if pageReadsInFlight > 0 {
            streamedRows.removeAll { $0.data.itemId == event.data.itemId && !event.data.itemId.isEmpty }
            streamedRows.append(event)
        }
        unpublishedDetail = updated
        guard publishTask == nil else { return true }
        publishTask = Task { [weak self] in
            try? await Task.sleep(for: Self.streamPublishInterval)
            guard let self, !Task.isCancelled else { return }
            publishTask = nil
            guard let pending = unpublishedDetail else { return }
            unpublishedDetail = nil
            live = pending
            transcript.streamed()
            model.detailLoaded(warm(pending), for: pending.session.id)
        }
        return true
    }

    private func advanceAppliedCursor(_ seq: UInt64) {
        if let applied = appliedCursor { appliedCursor = max(applied, seq) }
    }

    private func warm(_ detail: SessionDetail) -> WarmSession {
        WarmSession(detail: detail, older: olderItems, olderCursor: olderCursor, cursor: appliedCursor, allClaudeSubagents: metadata.allClaudeSubagents)
    }

    /// A stream resumed from a cached position brings the shown rows current
    /// without a page read.
    private func streamConnected(_ id: String) {
        guard selectedSessionID == id, detailStale, !streamAwaitsCursor, pageReadsInFlight == 0 else { return }
        detailStale = false
        endOpenInterval("resumed")
    }

    private func dropUnpublishedDetail() {
        publishTask?.cancel()
        publishTask = nil
        unpublishedDetail = nil
    }

    /// Applies a streamed journal row as a session page reads it. Returns nil
    /// for a row it cannot apply.
    static func applying(_ event: SessionStreamEvent, to detail: SessionDetail, older: inout [TimelineItem]) -> SessionDetail? {
        guard var timeline = detail.timeline else { return nil }
        let id = event.data.itemId
        if event.data.kind == "source-error" {
            timeline.unavailableReason = event.data.reason
        } else if event.data.op == "remove" {
            timeline.items.removeAll { $0.id == id }
            older.removeAll { $0.id == id }
        } else if let item = event.item {
            SessionStore.place(item, in: &timeline, older: &older)
            timeline.unavailableReason = nil
        } else {
            return nil
        }
        var updated = detail
        updated.timeline = timeline
        return updated
    }
}
