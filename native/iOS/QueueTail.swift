import Foundation

struct QueueTail: Equatable {
    struct Row: Identifiable, Equatable {
        var item: QueueState
        var leavingSince: Date? = nil
        var awaitsTurnEnd = false

        var id: String { TranscriptRowID.queue("\(item.listID)") }
        var isDead: Bool { item.status == "dead" }
        var isOwn: Bool { (item.author ?? "person") == "person" && PeerEnvelope(item.message).sender == nil }

        enum Controls: Equatable {
            case answer
            case waiting
            case none
        }

        var heading: String {
            if leavingSince != nil { return "Delivering" }
            if isDead { return "Delivery needs review" }
            if let sender = PeerEnvelope(item.message).senderName { return "Queued · From \(sender)" }
            return item.status == "inflight" ? "Delivering" : "Queued"
        }

        var reason: String? {
            guard isDead else { return nil }
            return item.lastError.flatMap { $0.isEmpty ? nil : $0 } ?? "It may already have reached the agent. Check the session before you answer what to do with it."
        }

        var controls: Controls {
            if leavingSince != nil { return .none }
            if isDead { return .answer }
            return item.status == "pending" ? .waiting : .none
        }
    }

    static let shownCount = 3
    static let leavesAfter: TimeInterval = 8
    private static let clockSkew: TimeInterval = 5

    let generation = UUID()
    private(set) var rows: [Row] = []
    private var dropped: Set<String> = []
    private var claims: [String: String] = [:]
    private(set) var problem: String?
    private var turnRunning = false
    var expanded = false

    var shown: [Row] {
        if expanded { return rows }
        let ranked = rows.sorted { rank($0) != rank($1) ? rank($0) < rank($1) : $0.item.id > $1.item.id }
        let kept = Set(ranked.prefix(Self.shownCount).map(\.id))
        return rows.filter { kept.contains($0.id) }
    }
    var hiddenCount: Int { rows.count - shown.count }
    var lastShownID: String? { shown.last?.id }
    var shownIDs: [String] { shown.map(\.id) }
    var nextDeparture: Date? {
        rows.compactMap { $0.leavingSince }.min()?.addingTimeInterval(Self.leavesAfter)
    }

    static func shows(_ item: QueueState) -> Bool {
        !item.isHistorical && ["pending", "inflight", "dead"].contains(item.status) && ["", "message"].contains(item.operation ?? "")
    }

    private func rank(_ row: Row) -> Int {
        row.isDead ? 0 : row.isOwn ? 1 : 2
    }

    mutating func update(active: [QueueState], timeline: [TimelineItem], turnRunning: Bool = false, now: Date) {
        self.turnRunning = turnRunning
        let listed = active.filter(Self.shows).sorted { $0.id < $1.id }
        let listedIDs = Set(listed.map(\.listID))
        dropped.formIntersection(listedIDs)
        let gone = rows.filter { !listedIDs.contains($0.item.listID) || dropped.contains($0.item.listID) }.map { row in
            var leaving = row
            leaving.leavingSince = row.awaitsTurnEnd ? now : row.leavingSince ?? now
            leaving.awaitsTurnEnd = row.awaitsTurnEnd && turnRunning
            return leaving
        }
        let current = listed.filter { !dropped.contains($0.listID) }.map { Row(item: $0) }
        let arrivals = timeline.filter { ($0.role == "user" && ($0.kind == "message" || $0.kind == "attachment")) || ($0.role == "peer" && $0.kind == "message") || $0.shown != nil }
        let arrived = Set(arrivals.map(\.id))
        claims = claims.filter { arrived.contains($0.key) }
        let candidates = (current + gone).sorted { $0.item.id < $1.item.id }
        let expired = { (row: Row) in row.leavingSince.map { now.timeIntervalSince($0) >= Self.leavesAfter } ?? false }
        let waiting = { (row: Row) in row.isDead && row.leavingSince == nil }
        let sendOrder = { (row: Row) in row.leavingSince != nil ? 0 : row.item.status == "inflight" ? 1 : 2 }
        let claimed = Set(claims.values)
        var matched = Set(candidates.filter { claimed.contains($0.item.listID) }.map(\.id))
        var unmatched = arrivals.filter { claims[$0.id] == nil }
        for row in candidates.sorted(by: { (sendOrder($0), $0.item.id) < (sendOrder($1), $1.item.id) }) where !waiting(row) && !expired(row) && !matched.contains(row.id) {
            guard let index = unmatched.firstIndex(where: { Self.delivered(row.item, as: $0) }) else { continue }
            let rival = row.leavingSince == nil && candidates.contains { other in
                other.id != row.id && other.leavingSince == nil && !waiting(other) && !matched.contains(other.id) && Self.sender(of: other.item) != Self.sender(of: row.item) && Self.delivered(other.item, as: unmatched[index])
            }
            if rival { continue }
            claims[unmatched[index].id] = row.item.listID
            matched.insert(row.id)
            unmatched.remove(at: index)
        }
        rows = candidates.filter { row in
            if waiting(row) { return true }
            return !expired(row) && !matched.contains(row.id)
        }
        if hiddenCount == 0 { expanded = false }
    }

    mutating func drop(_ row: Row) {
        dropped.insert(row.item.listID)
        rows.removeAll { $0.id == row.id }
    }

    mutating func steered(_ row: Row, now: Date) {
        dropped.insert(row.item.listID)
        guard let index = rows.firstIndex(where: { $0.id == row.id }) else { return }
        rows[index].leavingSince = now
        rows[index].awaitsTurnEnd = turnRunning
    }

    mutating func report(_ problem: String?, from generation: UUID) {
        if generation == self.generation { self.problem = problem }
    }

    /// Delivery may mark how long ago a notice was sent, and a transcript may drop its wrapper or tag.
    static func noticeBody(_ text: String) -> String {
        var body = text.trimmingCharacters(in: .whitespacesAndNewlines)
        let close = "</agenthail-notice>"
        if body.hasPrefix("<agenthail-notice"), body.hasSuffix(close), let open = body.firstIndex(of: ">") {
            body = String(body[body.index(after: open)..<body.index(body.endIndex, offsetBy: -close.count)])
        }
        while let tag = ["[agenthail]", "[intent ledger]"].first(where: { body.hasPrefix($0) }) {
            body = String(body.dropFirst(tag.count)).trimmingCharacters(in: .whitespacesAndNewlines)
        }
        if let marker = body.range(of: #"^\(sent [^()\n]{1,40} ago\) "#, options: .regularExpression) {
            body.removeSubrange(marker)
        }
        return body.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    static let commandLineSender = "agenthail/cli: Agenthail CLI"

    private static func source(of queued: QueueState) -> String? {
        guard let id = queued.sourceSessionId, !id.isEmpty else { return nil }
        guard let range = id.range(of: HostCatalog.separator, options: .backwards) else { return id }
        return String(id[range.upperBound...])
    }

    private static func sender(of queued: QueueState) -> String {
        source(of: queued) ?? queued.author ?? "person"
    }

    private static let channelLabel = #"^\[from [^\]\n]+ via #[^\]\n]+\] "#

    enum Arrival { case asPerson, asPeer, asEither }

    static func arrival(of queued: QueueState) -> Arrival {
        if let source = source(of: queued), !["agenthail-person", "agenthail"].contains(source) { return .asPeer }
        return queued.message.range(of: channelLabel, options: .regularExpression) != nil ? .asEither : .asPerson
    }

    private static func withoutChannelLabel(_ text: String) -> String {
        text.replacingOccurrences(of: channelLabel, with: "", options: .regularExpression)
    }

    private static let commandLineNames: Set<String> = ["Agenthail CLI", "the Agenthail CLI"]

    private static func displayName(_ sender: String) -> String {
        var name = sender.trimmingCharacters(in: .whitespacesAndNewlines)
        if name.hasPrefix("agenthail/"), let colon = name.range(of: ": ") { name = String(name[colon.upperBound...]) }
        return String(name.unicodeScalars.filter { !"\"<>[]".unicodeScalars.contains($0) && !CharacterSet.controlCharacters.contains($0) }).trimmingCharacters(in: .whitespaces)
    }

    private static func sentBy(_ queued: QueueState, _ sender: String?) -> Bool {
        guard let sender, !sender.isEmpty else { return true }
        let name = displayName(sender)
        if let label = queued.message.range(of: channelLabel, options: .regularExpression) {
            let named = String(queued.message[label].dropFirst("[from ".count)).components(separatedBy: " via #").dropLast().joined(separator: " via #")
            return displayName(named) == name
        }
        if source(of: queued) == "agenthail-cli" { return commandLineNames.contains(name) }
        guard let names = queued.senderNames, !names.isEmpty else { return true }
        return names.contains { known in
            let known = displayName(known)
            return known == name || name.hasSuffix("…") && known.hasPrefix(String(name.dropLast()))
        }
    }

    private static func peerBody(_ text: String) -> String {
        noticeBody(text).replacingOccurrences(of: #"^(\[agenthail relay hops=\d+[^\]\n]*\] )\(sent [^()\n]{1,40} ago\) "#, with: "$1", options: .regularExpression)
    }

    static func delivered(_ queued: QueueState, as item: TimelineItem) -> Bool {
        if let raw = item.timestamp, let at = TimestampParser.date(raw), let sent = queued.queuedDate, at < sent.addingTimeInterval(-clockSkew) {
            return false
        }
        if item.role == "peer" {
            guard arrival(of: queued) != .asPerson, sentBy(queued, item.sender) else { return false }
            let sent = peerBody(withoutChannelLabel(PeerEnvelope(queued.message).body)), arrived = peerBody(item.text)
            return item.truncated ? !arrived.isEmpty && sent.unicodeScalars.starts(with: arrived.unicodeScalars) : sent == arrived
        }
        if item.shown != nil {
            let fromCommandLine = source(of: queued) == "agenthail-cli"
            guard fromCommandLine == (item.sender == commandLineSender), fromCommandLine || queued.shownMessage != queued.message else { return false }
            let sent = noticeBody(queued.message), arrived = noticeBody(item.text)
            return item.truncated ? !arrived.isEmpty && sent.hasPrefix(arrived) : sent == arrived
        }
        let route = arrival(of: queued)
        guard route != .asPeer else { return false }
        let text = PeerEnvelope(queued.message).body.trimmingCharacters(in: .whitespacesAndNewlines)
        let attachments = queued.attachments ?? []
        if item.kind == "attachment" {
            return text.isEmpty && attachments.contains { $0.mediaType.hasPrefix("image/") }
        }
        guard !text.isEmpty else { return false }
        return item.carries(text) || route == .asEither && item.carries(withoutChannelLabel(text))
    }
}
