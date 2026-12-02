import Foundation

struct RowAttention: Codable, Hashable, Sendable {
    let kind: String
    let reason: String
}

struct SessionAttention: Equatable {
    enum Kind: CaseIterable {
        case request
        case usageLimit
        case stopped
        case replacedRequest
    }

    let kind: Kind
    let reason: String
    var needsPerson: Bool { kind != .replacedRequest }

    init(kind: Kind, reason: String) {
        self.kind = kind
        self.reason = reason
    }

    init(_ row: RowAttention) {
        switch row.kind {
        case "request", "ask": kind = .request
        case "usageLimit": kind = .usageLimit
        case "replacedRequest": kind = .replacedRequest
        default: kind = .stopped
        }
        reason = row.reason
    }

    static func of(_ sessions: [SessionState]) -> [String: SessionAttention] {
        sessions.reduce(into: [:]) { result, session in
            if result[session.id] == nil, let attention = session.attention { result[session.id] = SessionAttention(attention) }
        }
    }
}

extension SessionState {
    // A daemon that sends display decides the need in attention; an older one leaves the wait itself to say.
    var needsPerson: Bool {
        if archived == true { return false }
        if let attention { return SessionAttention(attention).needsPerson }
        return display == nil && (waitingOn != nil || pendingAskID != nil)
    }

    static let unknownHolder = "an answer"

    var waitsOn: String {
        if let attention, SessionAttention(attention).needsPerson { return "you" }
        return heldByName.flatMap { $0.isEmpty ? nil : $0 } ?? Self.unknownHolder
    }
}
