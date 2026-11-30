import SwiftUI

enum ConversationRoute {
    private static let projectPrefix = "\u{0}project:"

    static func project(_ id: String) -> String { projectPrefix + id }

    static func projectID(_ route: String) -> String? {
        route.hasPrefix(projectPrefix) ? String(route.dropFirst(projectPrefix.count)) : nil
    }
}

private extension View {
    @ViewBuilder
    func prominent(_ primary: Bool) -> some View {
        if primary { buttonStyle(.borderedProminent) } else { buttonStyle(.bordered) }
    }
}

private struct PhoneProjectBriefControl: View {
    let ask: (String) async throws -> String
    @State private var brief = ProjectBriefAsk()

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Button {
                Task { await brief.ask(ask) }
            } label: {
                if brief.asking { ProgressView() } else { Text(ProjectBrief.title) }
            }
            .buttonStyle(.bordered)
            .disabled(brief.asking)
            .accessibilityIdentifier("project-brief")
            if let text = brief.failure ?? brief.notice {
                Text(text)
                    .font(.caption)
                    .foregroundStyle(brief.failure == nil ? AnyShapeStyle(PhonePalette.muted) : AnyShapeStyle(PhonePalette.failed))
                    .accessibilityIdentifier("project-brief-notice")
            }
        }
    }
}

struct ProjectScreen: View {
    var model: AgenthailIOSModel
    let projectID: String
    let openSession: (String) -> Void
    @State private var sheet: ProjectSheet?
    @State private var confirmation: ProjectConfirmation?
    @State private var place: NewSessionPlace?
    @State private var messaging: ListedProject?
    @State private var showingEarlier = false
    @State private var earlierStalled = false
    @State private var answering: DecisionItem?
    @State private var worktrees = WorktreeShelf()

    private var project: ListedProject? { model.projects[projectID] }

    var body: some View {
        Group {
            if let project {
                content(project, ProjectContents.build(project, sessions: model.projectSessions(project)))
            } else {
                ContentUnavailableView("Project not found", systemImage: "folder", description: Text("It may have been removed or its computer is not paired."))
            }
        }
        .phoneBackdrop(.list)
        .sheet(item: $place) { place in NewSessionSheet(model: model, place: place) }
        .sheet(item: $sheet) { sheet in IOSProjectSheetView(model: model, sheet: sheet) }
        .sheet(item: $messaging) { project in IOSProjectMessageSheet(model: model, project: project) }
        .sheet(item: $answering) { item in
            DecisionSheet(model: model, item: item, title: model.sessionName(item.sessionId), open: { answering = nil; openSession(item.sessionId) }) {
                answering = nil
                model.decisionFeed.refresh()
            }
        }
        .alert(confirmation?.message ?? "", isPresented: Binding(get: { confirmation != nil }, set: { if !$0 { confirmation = nil } }), presenting: confirmation) { confirmation in
            Button(confirmation.action, role: .destructive) { Task { model.settle(await confirmation.run()) } }
            Button("Cancel", role: .cancel) {}
        }
        .refreshable {
            await model.refresh(fresh: true)
            if let project { await loadWorktrees(project) }
        }
        .task(id: projectID) {
            let model = model, projectID = projectID
            worktrees.follow { shelf in
                guard let current = model.projects[projectID] else { return }
                await shelf.load(projectID) { await model.projectWorktrees(current) }
            }
            if let project { await loadWorktrees(project) }
        }
        .onChange(of: project.map { model.sessionListing.worktreeHosts($0).map { "\($0.id):\(model.catalogCursors[$0.id] ?? 0)" } } ?? []) { worktrees.sourceChanged() }
    }

    private func loadWorktrees(_ project: ListedProject) async {
        await worktrees.load(projectID) { await model.projectWorktrees(project) }
    }

    private func content(_ project: ListedProject, _ contents: ProjectContents) -> some View {
        let computers = Set(project.state.checkouts.map(\.host.id)).count
        let rows = model.inboxStops.rows(in: projectID, of: model.qualifiedProjects, projectOf: model.projectOfSession())
        let waiting = DecisionInbox(decisions: rows.compactMap { if case .decision(let item) = $0 { item } else { nil } })
        let stops = rows.filter { if case .decision = $0 { false } else { true } }
        return overview(project, contents, stops: stops, waiting: waiting)
        .navigationTitle(project.state.displayName)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .principal) {
                VStack(spacing: 0) {
                    Text(project.state.displayName).font(.headline)
                    if computers > 1 { Text("\(computers) computers").font(.caption).foregroundStyle(PhonePalette.muted) }
                }
            }
            ToolbarItem(placement: .primaryAction) {
                Menu {
                    IOSProjectMenuItems(model: model, project: project, sheet: $sheet, confirmation: $confirmation, place: $place, messaging: $messaging)
                } label: {
                    Label("Project settings", systemImage: "ellipsis.circle")
                }
            }
        }
    }

    private func overview(_ project: ListedProject, _ contents: ProjectContents, stops: [InboxStop], waiting: DecisionInbox) -> some View {
        List {
            if !stops.isEmpty {
                Section("\(DecisionGroup.stopped.title) · \(stops.count)") {
                    ForEach(stops) { stop in
                        Button { openSession(stop.sessionID) } label: {
                            VStack(alignment: .leading, spacing: 4) {
                                Text(stop.title(name: model.sessionName)).font(.headline).lineLimit(2)
                                Text(stop.summary).font(.caption).foregroundStyle(PhonePalette.muted).lineLimit(2)
                            }
                            .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("project-stop-" + stop.id)
                    }
                }
            }
            if !waiting.isEmpty {
                DecisionSections(model: model, inbox: waiting, open: openSession) { answering = $0 }
            }
            Section("Lead") {
                leadCard(project, contents)
                if let leads = ProjectContents.leadsLine(project) {
                    Text(leads)
                        .font(.caption).foregroundStyle(PhonePalette.muted)
                        .accessibilityIdentifier("project-leads")
                }
            }
            nowSection(contents.now)
            workSection(project)
            if worktrees.key == projectID, worktrees.shown {
                PhoneWorktreeSection(model: model, shelf: worktrees) { await loadWorktrees(project) }
            }
            if showingEarlier {
                Section("Earlier") {
                    ForEach(contents.earlier) { row($0) }
                    if model.sessionListing.hasEarlier(project), earlierStalled {
                        VStack(alignment: .leading, spacing: 6) {
                            Text(model.sessionListing.listingError ?? "Earlier sessions didn't load.").font(.subheadline).foregroundStyle(PhonePalette.muted)
                            Button("Try Again") { earlierStalled = false }.buttonStyle(.borderless)
                        }
                        .accessibilityIdentifier("project-earlier-stalled")
                    } else if model.sessionListing.hasEarlier(project) {
                        ProgressView().frame(maxWidth: .infinity).listRowBackground(Color.clear)
                            .task(id: contents.earlier.count) { await readEarlier(project, past: contents.earlier.count) }
                    } else if contents.earlier.isEmpty {
                        Text("No earlier sessions").foregroundStyle(PhonePalette.muted)
                    }
                }
            }
            Section {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 10) { projectActions(project, contents, fill: false) }
                    VStack(spacing: 10) { projectActions(project, contents, fill: true) }
                }
                .lineLimit(1)
                .frame(maxWidth: .infinity)
                .listRowBackground(Color.clear)
            }
        }
        .listStyle(.insetGrouped)
    }

    @ViewBuilder private func projectActions(_ project: ListedProject, _ contents: ProjectContents, fill: Bool) -> some View {
        Button { newSession(project) } label: { Text("New session").frame(maxWidth: fill ? .infinity : nil) }
            .buttonStyle(.borderedProminent)
        Button { sheet = .lead(project.state) } label: { Text(contents.lead == nil ? "New lead" : "Change lead").frame(maxWidth: fill ? .infinity : nil) }
            .buttonStyle(.bordered)
        if project.state.archived != true {
            Button { messaging = project } label: { Text("Message…").frame(maxWidth: fill ? .infinity : nil) }
                .buttonStyle(.bordered)
                .accessibilityIdentifier("project-message")
        }
    }

    private func readEarlier(_ project: ListedProject, past count: Int) async {
        while !Task.isCancelled {
            let place = model.sessionListing.earlierPlace(project)
            await model.sessionListing.listEarlier(project)
            if model.sessionListing.earlierPlace(project) == place, model.sessionListing.hasEarlier(project), !Task.isCancelled {
                earlierStalled = true
                return
            }
            guard model.sessionListing.hasEarlier(project), ProjectContents.build(project, sessions: model.projectSessions(project)).earlier.count == count else { return }
        }
    }

    private func workSection(_ project: ListedProject) -> some View {
        Section("Work") {
            PhoneProjectWork(model: model, project: project)
                .listRowInsets(EdgeInsets())
        }
    }

    private func nowSection(_ now: ProjectNow) -> some View {
        Section {
            if now.count == 0 {
                Text("Nothing in the last day").foregroundStyle(PhonePalette.muted)
            }
            ForEach(now.groups) { group in
                if now.showsGroups {
                    Text(group.title)
                        .font(.footnote.weight(.semibold)).foregroundStyle(PhonePalette.muted)
                        .lineLimit(1).truncationMode(.middle)
                        .listRowInsets(EdgeInsets(top: 14, leading: 16, bottom: 0, trailing: 16))
                        .listRowSeparator(.hidden, edges: .bottom)
                        .accessibilityAddTraits(.isHeader)
                        .accessibilityIdentifier("project-now-group-" + group.id)
                }
                ForEach(group.sessions) { session in
                    if now.showsGroups, session.id == group.sessions.first?.id {
                        row(session).listRowInsets(EdgeInsets(top: 6, leading: 16, bottom: 11, trailing: 16))
                    } else {
                        row(session)
                    }
                }
            }
        } header: {
            HStack {
                Text(now.count == 0 ? "Now" : "Now · \(now.count)")
                Spacer()
                if !showingEarlier { Button("Earlier") { showingEarlier = true }.textCase(nil).accessibilityIdentifier("project-earlier") }
            }
        }
    }

    @ViewBuilder
    private func leadCard(_ project: ListedProject, _ contents: ProjectContents) -> some View {
        if let lead = contents.lead {
            VStack(alignment: .leading, spacing: 10) {
                if let session = contents.leadSession {
                    Button { openSession(session.id) } label: {
                        HStack(alignment: .top, spacing: 12) {
                            SessionAvatar(surface: session.surface, ring: SessionRing.kind(session, needsYou: model.sessionAttention[session.id]?.needsPerson == true, finished: model.finishedUnseen.contains(session.id)))
                            IOSSessionRow(session: session, title: "@" + lead.name, showsHost: true, showsTime: false)
                        }
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("project-lead")
                    TimelineView(.everyMinute) { context in
                        Text(SessionRowTime.status(session, now: context.date))
                            .font(.subheadline).foregroundStyle(PhonePalette.muted)
                            .accessibilityIdentifier("project-lead-status")
                    }
                    HStack(spacing: 10) {
                        ForEach(Array(ProjectContents.leadActions(session).enumerated()), id: \.offset) { index, action in
                            switch action {
                            case .resume(let enabled, let lifecycle):
                                Button("Resume") { resume(session, lifecycle: lifecycle) }
                                    .disabled(!enabled)
                                    .accessibilityIdentifier("project-lead-resume")
                                    .prominent(index == 0)
                            case .open:
                                Button("Open") { openSession(session.id) }.prominent(index == 0)
                            case .message:
                                Button("Message") { openSession(session.id) }.prominent(index == 0)
                            }
                        }
                    }
                    if !session.isWorking && session.isUnavailable {
                        Text("Resume needs \(session.host?.name ?? "its computer") to be reachable.")
                            .font(.caption).foregroundStyle(PhonePalette.muted)
                    }
                } else {
                    Text("@" + lead.name).font(.headline)
                    Text("\(SessionStyle.agentName(lead.surface)) · \(ProjectContents.leadNote(lead))").font(.subheadline).foregroundStyle(PhonePalette.muted)
                }
                if let replaced = lead.replaced {
                    TimelineView(.everyMinute) { context in
                        Text(replaced.detail(now: context.date))
                            .font(.caption).foregroundStyle(PhonePalette.muted)
                            .accessibilityIdentifier("project-lead-replaced")
                    }
                }
                if project.state.archived != true {
                    PhoneProjectBriefControl { key in try await model.brief(project, lead: lead, idempotencyKey: key) }
                        .id(ProjectContents.key(of: project))
                }
            }
            .padding(.vertical, 4)
        } else {
            VStack(alignment: .leading, spacing: 10) {
                Text("No lead yet").font(.headline)
                Text("A lead keeps this project's work in one conversation you can come back to.").font(.subheadline).foregroundStyle(PhonePalette.muted)
                Button("Start a lead") { sheet = .lead(project.state) }.buttonStyle(.borderedProminent).accessibilityIdentifier("project-start-lead")
            }
            .padding(.vertical, 4)
        }
    }

    private func row(_ session: SessionState) -> some View {
        Button { openSession(session.id) } label: {
            HStack(alignment: .top, spacing: 12) {
                SessionAvatar(surface: session.surface, ring: SessionRing.kind(session, needsYou: model.sessionAttention[session.id]?.needsPerson == true, finished: model.finishedUnseen.contains(session.id)))
                IOSSessionRow(session: session, showsHost: model.showsHostNames)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("project-session-" + session.id)
    }

    private func resume(_ session: SessionState, lifecycle: Bool) {
        if lifecycle { Task { await model.resume(session.id) } }
        openSession(session.id)
    }

    private func newSession(_ project: ListedProject) {
        guard let checkout = project.state.checkouts.first(where: { $0.archived != true }) else { return }
        place = NewSessionPlace(host: model.creationHost(for: checkout, of: project), folder: checkout.rootPath)
    }
}
