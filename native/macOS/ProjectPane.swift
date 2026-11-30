import SwiftUI

extension ProjectContents {
    static func build(_ project: ProjectState, sessions: [SessionState], localName: String?) -> ProjectContents {
        let lead = project.leads.first
        return build(lead: lead, leadID: lead.flatMap(leadSessionID), projectID: project.id, sessions: sessions, computers: Set(project.checkouts.map(\.host.id)).count, localName: localName ?? "this computer")
    }
}

extension View {
    @ViewBuilder
    func opensProject(_ projectID: String?, model: AgenthailModel, pane: SessionPane, shown: Bool? = nil) -> some View {
        if let projectID, model.projects.contains(where: { $0.id == projectID }) {
            Button { pane.showProject(projectID) } label: { self.contentShape(Rectangle()) }
                .buttonStyle(.plain)
                .selectionMark(shown ?? (pane.shownProjectID == projectID), bar: true)
                .accessibilityHint("Opens the project")
                .accessibilityIdentifier("open-project-" + projectID)
        } else {
            self
        }
    }
}

private extension View {
    @ViewBuilder
    func prominent(_ primary: Bool) -> some View {
        if primary { buttonStyle(.borderedProminent).tint(DesktopPalette.accent) } else { buttonStyle(.bordered) }
    }
}

private struct ProjectBriefControl: View {
    let lead: String
    let ask: (String) async throws -> String
    @State private var brief = ProjectBriefAsk()

    var body: some View {
        VStack(alignment: .leading, spacing: DesktopSpace.xs) {
            Button(ProjectBrief.title) { Task { await brief.ask(ask) } }
                .buttonStyle(.bordered)
                .disabled(brief.asking)
                .help("Ask @\(lead) for a brief on everything since you last wrote to this project")
                .accessibilityIdentifier("project-brief")
            if let text = brief.failure ?? brief.notice {
                Text(text)
                    .font(.system(size: DesktopType.meta))
                    .foregroundStyle(brief.failure == nil ? DesktopPalette.text2 : DesktopPalette.failed)
                    .textSelection(.enabled)
                    .accessibilityIdentifier("project-brief-notice")
            }
        }
    }
}

struct ProjectPane: View {
    var model: AgenthailModel
    var pane: SessionPane
    let project: ProjectState
    @State private var showingEarlier = false
    @State private var worktrees = WorktreeShelf()

    var body: some View {
        let contents = ProjectContents.build(project, sessions: model.inDaemonOrder(model.knownSessions), localName: model.daemon?.host?.name)
        ScrollView {
            VStack(alignment: .leading, spacing: DesktopSpace.l) {
                header(contents)
                decisions
                card("Lead") { lead(contents) }
                card(contents.now.count == 0 ? "Now" : "Now · \(contents.now.count)", trailing: showingEarlier ? nil : ("Show earlier", { showingEarlier = true })) {
                    if contents.now.count == 0 { empty("Nothing in the last day") }
                    ForEach(contents.now.groups) { group in
                        if contents.now.showsGroups {
                            Text(group.title)
                                .font(.system(size: DesktopType.secondary, weight: .medium)).foregroundStyle(DesktopPalette.text2)
                                .lineLimit(1).truncationMode(.middle)
                                .padding(.top, DesktopSpace.xs)
                                .accessibilityIdentifier("project-now-group-" + group.id)
                        }
                        rows(group.sessions)
                    }
                }
                card("Work") { ProjectWorkPane(model: model, project: project) }
                if worktrees.key == project.id, worktrees.shown {
                    card(ProjectWorktrees.title(worktrees.rows.count)) { ProjectWorktreeRows(model: model, shelf: worktrees, reload: loadWorktrees) }
                }
                if showingEarlier {
                    card("Earlier") {
                        if contents.earlier.isEmpty && !model.hasEarlier(project.id) { empty("No earlier sessions") }
                        rows(contents.earlier)
                        if model.hasEarlier(project.id) {
                            ProgressView()
                                .controlSize(.small)
                                .frame(maxWidth: .infinity)
                                .task(id: model.pages.listings[model.earlierRequest(project.id)]?.rows.count ?? -1) { await model.listEarlier(project.id) }
                        }
                    }
                }
                card("Folders") { folders }
            }
            .frame(maxWidth: 960, alignment: .topLeading)
            .padding(DesktopSpace.xl)
            .frame(maxWidth: .infinity, alignment: .top)
        }
        .scrimText()
        .backdropSurface(DesktopPalette.window)
        .task(id: project.id) {
            let model = model, projectID = project.id
            worktrees.follow { shelf in await Self.loadWorktrees(into: shelf, model: model, projectID: projectID) }
            await loadWorktrees()
        }
        .onChange(of: model.catalogPosition.cursor) { worktrees.sourceChanged() }
    }

    private func loadWorktrees() async {
        await Self.loadWorktrees(into: worktrees, model: model, projectID: project.id)
    }

    private static func loadWorktrees(into shelf: WorktreeShelf, model: AgenthailModel, projectID: String) async {
        let api = model.api
        await shelf.load(projectID) {
            guard let api else { return WorktreeListing(failure: ProjectWorktrees.loadFailure("Connect to your computer first.")) }
            do {
                return WorktreeListing(rows: try await api.projectWorktrees(projectID))
            } catch {
                return WorktreeListing(failure: ProjectWorktrees.loadFailure(AgenthailAPIError.userMessage(error)))
            }
        }
    }

    private func header(_ contents: ProjectContents) -> some View {
        let computers = Set(project.checkouts.map(\.host.id)).count
        let count = contents.now.count + contents.earlier.count + (contents.leadSession == nil ? 0 : 1)
        return HStack(alignment: .firstTextBaseline, spacing: DesktopSpace.s) {
            Text(project.displayName).font(.system(size: DesktopType.display, weight: .semibold)).foregroundStyle(DesktopPalette.text)
            Text("\(SessionTree.sessionCountLabel(count))\(computers > 1 ? " on \(computers) computers" : "")")
                .font(.system(size: DesktopType.secondary)).foregroundStyle(DesktopPalette.text2)
            if let chip = ProjectHeaderFacts.leadChip(project.leads) {
                ProjectLeadChipView(chip: chip) { pane.select($0) }
            }
            Spacer()
            if project.archived != true {
                ProjectBroadcastButton(project: project) { message, key in
                    try await model.broadcast(to: project, message: message, idempotencyKey: key)
                }
                .id(project.id)
            }
            Menu("Project settings") { ProjectMenuButtons(model: model, pane: pane, project: project) }
                .fixedSize()
            Button(contents.lead == nil ? "New lead…" : "Change lead…") { pane.projectSheet = .lead(project) }
            Button("New session") { newSession() }
                .prominent(true)
                .disabled(project.checkouts.allSatisfy { $0.archived == true })
        }
    }

    @ViewBuilder
    private func lead(_ contents: ProjectContents) -> some View {
        if let lead = contents.lead {
            VStack(alignment: .leading, spacing: DesktopSpace.s) {
                Text("@" + lead.name).font(.system(size: DesktopType.title, weight: .semibold)).foregroundStyle(DesktopPalette.text)
                if let session = contents.leadSession {
                    TimelineView(.everyMinute) { context in
                        Text([SessionRefinement.surfaceLabel(session.surface), session.remoteHostName ?? model.daemon?.host?.name, SessionRowTime.status(session, now: context.date)].compactMap { $0 }.joined(separator: " · "))
                            .font(.system(size: DesktopType.secondary)).foregroundStyle(DesktopPalette.text2)
                            .accessibilityIdentifier("project-lead-status")
                    }
                    HStack(spacing: DesktopSpace.s) {
                        ForEach(Array(ProjectContents.leadActions(session).enumerated()), id: \.offset) { index, action in
                            switch action {
                            case .resume(let enabled, let lifecycle):
                                Button("Resume") { resume(session, lifecycle: lifecycle) }.disabled(!enabled).prominent(index == 0)
                            case .open:
                                Button("Open") { pane.select(session.id) }.prominent(index == 0)
                            case .message:
                                Button("Message…") { pane.select(session.id) }.prominent(index == 0)
                            }
                        }
                    }
                    if !session.isWorking && session.isUnavailable {
                        Text("Resume needs \(session.remoteHostName ?? "its computer") to be reachable.")
                            .font(.system(size: DesktopType.meta)).foregroundStyle(DesktopPalette.text2)
                    }
                } else {
                    Text("\(SessionRefinement.surfaceLabel(lead.surface)) · \(ProjectContents.leadNote(lead))")
                        .font(.system(size: DesktopType.secondary)).foregroundStyle(DesktopPalette.text2)
                }
                if let replaced = lead.replaced {
                    TimelineView(.everyMinute) { context in
                        Text(replaced.detail(now: context.date))
                            .font(.system(size: DesktopType.meta)).foregroundStyle(DesktopPalette.text2)
                            .accessibilityIdentifier("project-lead-replaced")
                    }
                }
                if project.archived != true {
                    ProjectBriefControl(lead: lead.name) { key in try await model.brief(project, lead: lead.name, idempotencyKey: key) }
                        .id(project.id)
                }
            }
        } else {
            VStack(alignment: .leading, spacing: DesktopSpace.s) {
                Text("No lead yet").font(.system(size: DesktopType.title, weight: .semibold)).foregroundStyle(DesktopPalette.text)
                Text("A lead keeps this project's work in one conversation you can return to. Messages to it always land.")
                    .font(.system(size: DesktopType.secondary)).foregroundStyle(DesktopPalette.text2)
                Button("Start a lead") { pane.projectSheet = .lead(project) }.prominent(true)
            }
        }
    }

    private var folders: some View {
        VStack(alignment: .leading, spacing: DesktopSpace.xs) {
            ForEach(project.checkouts, id: \.self) { checkout in
                HStack(alignment: .firstTextBaseline, spacing: DesktopSpace.m) {
                    Text(checkout.host.state == "local" ? model.daemon?.host?.name ?? checkout.host.name : checkout.host.name)
                        .font(.system(size: DesktopType.secondary)).foregroundStyle(DesktopPalette.text2)
                        .frame(width: 110, alignment: .leading)
                        .lineLimit(1)
                    Text(checkout.rootPath)
                        .font(.system(size: DesktopType.caption, design: .monospaced)).foregroundStyle(DesktopPalette.text)
                        .lineLimit(1).truncationMode(.middle)
                        .textSelection(.enabled)
                }
            }
        }
    }

    @ViewBuilder
    private var decisions: some View {
        let items = model.inboxStops.rows(in: project.id, of: model.projects) { model.session($0)?.project?.id }
        if !items.isEmpty {
            card("Needs you · \(items.count)") {
                ForEach(items) { item in
                    Button {
                        pane.showInbox()
                        pane.selectedDecisionID = item.paneID
                    } label: {
                        VStack(alignment: .leading, spacing: 1) {
                            Text(item.title(name: model.sessionName)).font(.system(size: DesktopType.body)).foregroundStyle(DesktopPalette.text).lineLimit(1)
                            Text(item.paneSummary).font(.system(size: DesktopType.meta)).foregroundStyle(DesktopPalette.text2).lineLimit(2)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("project-decision-" + item.paneID)
                }
            }
        }
    }

    private func rows(_ sessions: [SessionState]) -> some View {
        ForEach(sessions) { session in
            Button { pane.select(session.id) } label: {
                SessionRowView(session: session, title: model.title(of: session), needsYou: model.sessionAttention[session.id]?.needsPerson == true, saysWaiting: true)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("project-session-" + session.id)
        }
    }

    private func card<Content: View>(_ title: String, trailing: (String, () -> Void)? = nil, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: DesktopSpace.s) {
            HStack {
                Text(title.uppercased()).font(.system(size: DesktopType.caption, weight: .semibold)).foregroundStyle(DesktopPalette.text2)
                Spacer()
                if let trailing {
                    Button(trailing.0, action: trailing.1).buttonStyle(.plain).font(.system(size: DesktopType.secondary)).foregroundStyle(DesktopPalette.accentText)
                }
            }
            content()
        }
        .padding(DesktopSpace.m)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(DesktopPalette.raised, in: RoundedRectangle(cornerRadius: DesktopRadius.card))
        .overlay(RoundedRectangle(cornerRadius: DesktopRadius.card).strokeBorder(DesktopPalette.line, lineWidth: 1))
    }

    private func empty(_ text: String) -> some View {
        Text(text).font(.system(size: DesktopType.secondary)).foregroundStyle(DesktopPalette.text2).padding(.vertical, DesktopSpace.xs)
    }

    private func resume(_ session: SessionState, lifecycle: Bool) {
        if lifecycle { model.perform(action: "session-lifecycle-resume", sessionID: session.id) }
        pane.select(session.id)
    }

    private func newSession() {
        guard let checkout = project.checkouts.first(where: { $0.archived != true }) else { return }
        pane.openNewSession(host: ProjectMenu.host(of: checkout), folder: checkout.rootPath)
    }
}
