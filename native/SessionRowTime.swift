import Foundation

enum SessionRowTime {
    static func working(_ session: SessionState, now: Date) -> String {
        guard let raw = session.activity?.busySince, let since = TimestampParser.date(raw), now.timeIntervalSince(since) >= 60 else { return "now" }
        return SessionActivity.duration(now.timeIntervalSince(since))
    }

    static func idle(_ session: SessionState) -> String? {
        guard let raw = session.lastActive, let date = TimestampParser.date(raw) else { return nil }
        return date.formatted(.relative(presentation: .numeric, unitsStyle: .abbreviated))
    }

    static func status(_ session: SessionState, now: Date) -> String {
        let kind = SessionDisplayKind.of(session, now: now)
        if kind == .working { return "Working " + working(session, now: now) }
        let label = SessionDisplayKind.daemon(session, now: now) != nil || session.archived == true ? SessionDisplayKind.label(session, now: now) : kind == .limited ? session.limitLabel ?? kind.label : kind.label
        return [label, idle(session)].compactMap { $0 }.joined(separator: " · ")
    }
}
