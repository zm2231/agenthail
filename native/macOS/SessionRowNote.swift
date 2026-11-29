import Foundation

enum SessionRowNote {
    static func text(_ session: SessionState, now: Date = Date()) -> String? {
        if let move = session.move { return move.label }
        switch SessionDisplayKind.of(session, now: now) {
        case .unavailable:
            return (daemonDetail(session, now: now) ?? session.unavailableReason).flatMap { $0.isEmpty ? nil : $0 }
        case .waiting:
            let label = SessionDisplayKind.label(session, now: now)
            return label == SessionDisplayKind.waiting.label ? nil : label
        case .working:
            return session.activity?.note(now: now)
        case .limited:
            return session.limitLabel ?? SessionDisplayKind.limited.label
        case .stopped:
            return (daemonDetail(session, now: now) ?? session.turnStop?.detail).map { "Stopped: \($0)" }
        case .finishing:
            return SessionDisplayKind.label(session, now: now)
        case .queued, .offline, .idle:
            return SessionDisplayKind.daemonSays(session, now: now)
        }
    }

    private static func daemonDetail(_ session: SessionState, now: Date) -> String? {
        guard let display = SessionDisplayKind.daemon(session, now: now), display.kind == SessionDisplayKind.local(session, now: now).rawValue else { return nil }
        return display.detail.flatMap { $0.isEmpty ? nil : $0 }
    }
}
