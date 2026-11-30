import SwiftUI

struct PhoneWorktreeSection: View {
    var model: AgenthailIOSModel
    var shelf: WorktreeShelf
    let reload: () async -> Void

    private var rows: [SessionState] { shelf.rows }

    var body: some View {
        Section(ProjectWorktrees.title(rows.count)) {
            ForEach(rows) { session in
                if let work = session.worktree { row(session, work) }
            }
            if let failure = shelf.loadFailure {
                VStack(alignment: .leading, spacing: 6) {
                    Text(failure).font(.caption).foregroundStyle(PhonePalette.failed).fixedSize(horizontal: false, vertical: true)
                    Button("Try Again") { Task { await reload() } }.buttonStyle(.borderless)
                }
                .accessibilityIdentifier("project-worktrees-failed")
            }
            if let text = shelf.sectionNotice {
                Text(text).font(.caption).foregroundStyle(PhonePalette.muted).accessibilityIdentifier("project-worktree-notice")
            }
        }
        .confirmationDialog(confirmTitle, isPresented: Binding(get: { confirming != nil }, set: { if !$0 { shelf.confirming = nil } }), titleVisibility: .visible, presenting: confirming) { pending in
            Button("Delete and remove", role: .destructive) { clean(pending.session, pending.paths) }
            Button("Cancel", role: .cancel) { shelf.confirming = nil }
        } message: { pending in
            Text(pending.paths.joined(separator: "\n"))
        }
    }

    private struct Pending {
        let session: SessionState
        let paths: [String]
    }

    private var confirming: Pending? {
        guard let id = shelf.confirming, let session = rows.first(where: { $0.id == id }), let work = session.worktree,
              case .removeAnyway(let paths) = WorktreeOffer(work) else { return nil }
        return Pending(session: session, paths: paths)
    }

    private var confirmTitle: String { confirming.map { WorktreeOffer.confirmation($0.paths) } ?? "" }

    private func row(_ session: SessionState, _ work: WorkState) -> some View {
        let offer = WorktreeOffer(work)
        return VStack(alignment: .leading, spacing: 6) {
            Text(work.title).font(.subheadline.monospaced()).lineLimit(1).truncationMode(.middle).textSelection(.enabled)
            if let hint = work.hint {
                Text(hint.reason).font(.caption).foregroundStyle(PhonePalette.muted).fixedSize(horizontal: false, vertical: true)
                if let command = hint.command {
                    Text(command).font(.caption.monospaced()).foregroundStyle(PhonePalette.muted).textSelection(.enabled)
                        .accessibilityIdentifier("project-worktree-command-" + session.id)
                }
            }
            HStack(spacing: 10) {
                if offer == .remove {
                    action("Remove", id: "project-worktree-remove-" + session.id) { clean(session, []) }
                } else {
                    action("Check again", id: "project-worktree-check-" + session.id) { clean(session, []) }
                }
                if case .removeAnyway = offer {
                    action("Remove anyway…", id: "project-worktree-anyway-" + session.id) { shelf.confirming = session.id }
                }
            }
            if offer == .remove {
                Text(ProjectWorktrees.removeNote).font(.caption).foregroundStyle(PhonePalette.muted).fixedSize(horizontal: false, vertical: true)
            }
            if let text = shelf.notice(for: session.id) {
                Text(text).font(.caption).foregroundStyle(PhonePalette.muted).accessibilityIdentifier("project-worktree-notice-" + session.id)
            }
            if let failure = shelf.failure, failure.sessionID == session.id {
                Text(failure.message).font(.caption).foregroundStyle(PhonePalette.failed).textSelection(.enabled)
                    .accessibilityIdentifier("project-worktree-failure-" + session.id)
            }
        }
        .padding(.vertical, 4)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("project-worktree-" + session.id)
    }

    private func action(_ title: String, id: String, run: @escaping () -> Void) -> some View {
        Button(title, action: run).buttonStyle(.bordered).controlSize(.small).disabled(shelf.cleaning != nil).accessibilityIdentifier(id)
    }

    private func clean(_ session: SessionState, _ paths: [String]) {
        Task {
            await shelf.clean(session, removeIgnored: paths, post: { session, paths in
                try await model.cleanWorktree(session.id, removeIgnored: paths)
            }, reload: reload)
        }
    }
}
