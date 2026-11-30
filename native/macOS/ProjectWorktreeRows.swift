import SwiftUI

struct ProjectWorktreeRows: View {
    var model: AgenthailModel
    var shelf: WorktreeShelf
    let reload: () async -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: DesktopSpace.m) {
            ForEach(shelf.rows) { session in
                if let work = session.worktree { row(session, work) }
            }
            if let failure = shelf.loadFailure {
                HStack(alignment: .firstTextBaseline) {
                    Text(failure).font(.system(size: DesktopType.meta)).foregroundStyle(DesktopPalette.failed).textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: DesktopSpace.s)
                    button("Try Again", id: "project-worktrees-retry") { Task { await reload() } }
                }
                .accessibilityIdentifier("project-worktrees-failed")
            }
            if let text = shelf.sectionNotice {
                Text(text).font(.system(size: DesktopType.meta)).foregroundStyle(DesktopPalette.text2).textSelection(.enabled)
                    .accessibilityIdentifier("project-worktree-notice")
            }
        }
    }

    private func row(_ session: SessionState, _ work: WorkState) -> some View {
        let offer = WorktreeOffer(work)
        return VStack(alignment: .leading, spacing: DesktopSpace.xs) {
            Text(work.title).font(.system(size: DesktopType.secondary, design: .monospaced)).lineLimit(1).truncationMode(.middle).textSelection(.enabled)
                .help(work.path)
            if let hint = work.hint {
                note(hint.reason)
                if let command = hint.command {
                    Text(command).font(.system(size: DesktopType.meta, design: .monospaced)).foregroundStyle(DesktopPalette.text2).textSelection(.enabled)
                        .accessibilityIdentifier("project-worktree-command-" + session.id)
                }
            }
            if case .removeAnyway(let paths) = offer, shelf.confirming == session.id {
                confirm(session, paths)
            } else {
                HStack(spacing: DesktopSpace.s) {
                    if offer == .remove {
                        button("Remove", id: "project-worktree-remove-" + session.id) { clean(session, []) }
                    } else {
                        button("Check again", id: "project-worktree-check-" + session.id) { clean(session, []) }
                    }
                    if case .removeAnyway = offer {
                        button("Remove anyway…", id: "project-worktree-anyway-" + session.id) { shelf.confirming = session.id }
                    }
                }
                if offer == .remove { note(ProjectWorktrees.removeNote) }
            }
            if let text = shelf.notice(for: session.id) {
                Text(text).font(.system(size: DesktopType.meta)).foregroundStyle(DesktopPalette.text2).textSelection(.enabled)
                    .accessibilityIdentifier("project-worktree-notice-" + session.id)
            }
            if let failure = shelf.failure, failure.sessionID == session.id {
                Text(failure.message).font(.system(size: DesktopType.meta)).foregroundStyle(DesktopPalette.failed).textSelection(.enabled)
                    .accessibilityIdentifier("project-worktree-failure-" + session.id)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("project-worktree-" + session.id)
    }

    private func confirm(_ session: SessionState, _ paths: [String]) -> some View {
        VStack(alignment: .leading, spacing: DesktopSpace.xs) {
            note(WorktreeOffer.confirmation(paths))
            ForEach(paths, id: \.self) { path in
                Text(path).font(.system(size: DesktopType.meta, design: .monospaced)).textSelection(.enabled)
            }
            HStack(spacing: DesktopSpace.s) {
                button("Delete and remove", id: "project-worktree-delete-" + session.id, prominent: true) { clean(session, paths) }
                button("Cancel", id: "project-worktree-cancel-" + session.id) { shelf.confirming = nil }
            }
        }
    }

    private func note(_ text: String) -> some View {
        Text(text).font(.system(size: DesktopType.meta)).foregroundStyle(DesktopPalette.text2).fixedSize(horizontal: false, vertical: true)
    }

    @ViewBuilder
    private func button(_ title: String, id: String, prominent: Bool = false, action: @escaping () -> Void) -> some View {
        let base = Button(title, action: action).controlSize(.small).disabled(shelf.cleaning != nil).accessibilityIdentifier(id)
        if prominent { base.buttonStyle(.borderedProminent).tint(DesktopPalette.accent) } else { base.buttonStyle(.bordered) }
    }

    private func clean(_ session: SessionState, _ paths: [String]) {
        Task {
            await shelf.clean(session, removeIgnored: paths, post: { session, paths in
                guard let api = model.api else { throw AgenthailAPIError.unavailable("Connect to your computer first.") }
                return try await api.workClean(sessionID: session.id, removeIgnored: paths)
            }, reload: reload)
        }
    }
}
