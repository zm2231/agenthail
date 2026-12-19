import Foundation

// The daemon's display wins; local() mirrors its sessionDisplayState for an older daemon, and scripts/fixtures/session-display-vectors.json holds both to it.
enum SessionDisplayKind: String, CaseIterable, Identifiable {
    case unavailable, waiting, working, limited, stopped, finishing, queued, offline, idle

    var id: String { rawValue }

    static let downHostStates: Set<String> = ["unreachable", "unauthorized", "incompatible"]

    var label: String {
        switch self {
        case .unavailable: "Unavailable"
        case .waiting: "Waiting on you"
        case .working: "Working"
        case .limited: "Usage limit"
        case .stopped: "Stopped"
        case .finishing: "Finishing"
        case .queued: "Queued"
        case .offline: "Offline"
        case .idle: "Idle"
        }
    }

    var symbol: String {
        switch self {
        case .unavailable: "exclamationmark.triangle"
        case .waiting: "questionmark.bubble"
        case .working: "waveform"
        case .limited: "gauge.with.dots.needle.100percent"
        case .stopped: "exclamationmark.octagon"
        case .finishing: "hourglass"
        case .queued: "tray.and.arrow.down"
        case .offline, .idle: "circle"
        }
    }

    static func idleLead(_ session: SessionState, now: Date = Date()) -> Bool {
        session.currentReason == "lead" && of(session, now: now) == .idle
    }

    static func label(_ session: SessionState, now: Date = Date(), waitingPlace: WaitingPlace? = nil, limit: String? = nil) -> String {
        if let display = daemon(session, now: now), display.kind == SessionDisplayKind.idle.rawValue { return display.label }
        return daemonSays(session, now: now) ?? localLabel(session, now: now, waitingPlace: waitingPlace, limit: limit)
    }

    private static func localLabel(_ session: SessionState, now: Date, waitingPlace: WaitingPlace?, limit: String?) -> String {
        switch local(session, now: now) {
        case .unavailable: "Unavailable"
        case .waiting: (waitingPlace ?? session.waitingPlace)?.label ?? "Waiting on you"
        case .working: session.workingLabel(now: now)
        case .limited: limit ?? session.limitLabel ?? "Usage limit"
        case .stopped: "Stopped"
        case .finishing: "Waiting on background work"
        case .queued: "Queued"
        case .offline: "Offline"
        case .idle: session.archived == true ? "Archived" : turnLabel(session.turnState) ?? (session.open ? "Idle" : "Closed")
        }
    }

    static func of(_ session: SessionState, now: Date = Date()) -> SessionDisplayKind {
        daemon(session, now: now).flatMap { SessionDisplayKind(rawValue: $0.kind) } ?? local(session, now: now)
    }

    static func daemonSays(_ session: SessionState, now: Date = Date()) -> String? {
        guard let display = daemon(session, now: now), let kind = SessionDisplayKind(rawValue: display.kind) else { return nil }
        let refined = kind == .idle ? !["Ready", "Closed"].contains(display.label) : display.label != kind.label
        return refined || local(session, now: now) != kind ? display.label : nil
    }

    static func daemon(_ session: SessionState, now: Date) -> SessionDisplay? {
        guard let display = session.display, SessionDisplayKind(rawValue: display.kind) != nil, !display.label.isEmpty else { return nil }
        if display.kind == SessionDisplayKind.idle.rawValue, session.archived != true, let sleeping = sleepingLabel(session.turnState, now: now) {
            return SessionDisplay(kind: display.kind, label: sleeping, detail: display.detail)
        }
        if display.kind == SessionDisplayKind.limited.rawValue, let raw = display.resetsAt, let resets = TimestampParser.date(raw), now >= resets {
            return nil
        }
        return display
    }

    static func settles(_ display: SessionDisplay, over session: SessionState) -> Bool {
        guard let kind = SessionDisplayKind(rawValue: display.kind) else { return false }
        let local = local(session)
        return kind == local || kind == .idle && [.queued, .offline, .unavailable].contains(local)
    }

    static func turnLabel(_ turn: SessionTurnState?) -> String? {
        guard let turn else { return nil }
        let reason = turn.reason ?? ""
        switch turn.state {
        case "done": return "Done"
        case "waiting_person": return "Needs you"
        case "continuing": return "Said it would continue"
        case "unjudged": return "Ended, not checked"
        case "waiting_work":
            if let sleeping = sleepingLabel(turn) { return sleeping }
            if turn.source == "event" { return "Waiting for " + reason }
            if turn.parked == true { return "Parked on " + reason }
            return reason.isEmpty ? "Waiting" : "Waiting on " + reason
        default: return nil
        }
    }

    static func sleepingLabel(_ turn: SessionTurnState?, now: Date = Date(), zone: TimeZone = .current) -> String? {
        guard let turn, turn.source == "sleep", let raw = turn.until, let until = TimestampParser.date(raw) else { return nil }
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = zone
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.timeZone = zone
        formatter.dateFormat = calendar.isDate(until, inSameDayAs: now) ? "h:mm a zzz" : "EEE h:mm a zzz"
        let reason = turn.reason ?? ""
        return "Sleeping until " + formatter.string(from: until) + (reason.isEmpty ? "" : " · " + reason)
    }

    static func local(_ session: SessionState, now: Date = Date()) -> SessionDisplayKind {
        if session.archived == true { return .idle }
        if downHostStates.contains(session.host?.state ?? "") || ["unknown", "notLoaded"].contains(session.status) {
            return .unavailable
        }
        if session.waitingOn != nil { return .waiting }
        if session.status == "busy" { return .working }
        if session.ask?.holdsSession == true { return .waiting }
        if let resume = session.limitResume, resume.state != "released" { return .limited }
        if let limit = session.usageLimit, !lifted(limit, now: now) { return .limited }
        if session.turnStop != nil { return .stopped }
        if session.backgroundTasks?.running == true { return .finishing }
        if session.queueCount > 0 { return .queued }
        if session.status == "offline" { return .offline }
        return .idle
    }

    static func overlaid(_ changed: SessionState, over before: SessionState) -> SessionState {
        guard changed.display != nil, local(changed) != local(before) || changed.archived != before.archived || changed.turnState != before.turnState else { return changed }
        var row = changed
        row.display = nil
        return row
    }

    private static func lifted(_ limit: UsageLimitState, now: Date) -> Bool {
        guard let resetsAt = limit.resetsAt, let date = TimestampParser.date(resetsAt) else { return false }
        return now >= date
    }
}
