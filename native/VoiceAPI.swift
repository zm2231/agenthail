import Foundation

struct VoiceState: Decodable {
    let `protocol`: Int
    let session: RawSession?
    let phase: String
    let attemptId: String?
    let skillDigest: String?
    let message: String?
    let sdp: String?
    let logSeq: Int64?
    let occupied: Bool
    let textReceipt: String?
    let target: RawSession?
    let routeMove: Int?
    let audioProvider: String?
    let codingProvider: String?
    /// The call's log as this client paged it; the host's state names only its newest entry.
    var events: [VoiceEvent] = []

    enum CodingKeys: String, CodingKey {
        case `protocol`, session, phase, attemptId, skillDigest, message, sdp, logSeq, occupied, textReceipt, target, routeMove, audioProvider, codingProvider
    }

    var truncated: Bool { events.contains { $0.method == "voice/log/truncated" || $0.method == "voice/log/gap" } }
    var hasCall: Bool { ["starting", "negotiating", "connected", "stopping", "unknown"].contains(phase) }
    var transcripts: [VoiceTranscript] {
        var result: [VoiceTranscript] = []
        var pending: [String: Int] = [:]
        for event in events {
            if event.method == "thread/realtime/started" { pending = [:] }
            guard let role = event.params.role, ["user", "assistant"].contains(role) else { continue }
            switch event.method {
            case "thread/realtime/transcript/delta":
                guard let delta = event.params.delta else { continue }
                if let index = pending[role] { result[index].text += delta }
                else {
                    pending[role] = result.count
                    result.append(VoiceTranscript(id: String(event.sequence), role: role, text: delta))
                }
            case "thread/realtime/transcript/done":
                guard let text = event.params.text else { continue }
                let index: Int
                if let open = pending.removeValue(forKey: role) { index = open; result[index].text = text }
                else { index = result.count; result.append(VoiceTranscript(id: String(event.sequence), role: role, text: text)) }
                let message = "voice-transcript:\(event.sequence)"
                if role == "user" { result[index].kept = kept(message) }
            default: break
            }
        }
        return result
    }

    func kept(_ messageId: String) -> VoiceKept? {
        var kept: VoiceKept?
        for event in events where event.params.messageId == messageId {
            switch event.method {
            case "voice/utterance/kept": kept = event.params.targetId.map { VoiceKept(messageId: messageId, targetId: $0) }
            case "voice/delegation/dispatched", "voice/delegation/held", "voice/delegation/failed": kept = nil
            default: break
            }
        }
        return kept
    }
}

struct VoiceEvent: Decodable {
    let sequence: Int64
    let method: String
    let params: Params
    struct Params: Decodable {
        let delta: String?
        let role: String?
        let text: String?
        let reason: String?
        let messageId: String?
        let targetId: String?
    }
}

struct VoiceTranscript: Identifiable {
    let id: String
    let role: String
    var text: String
    var kept: VoiceKept? = nil
}

/// An utterance voice kept, and the session it was said to: the only one it
/// can be sent on to.
struct VoiceKept: Equatable {
    let messageId: String
    let targetId: String
}

struct VoiceAction: Encodable {
    var action: String
    var attemptId: String? = nil
    var sdp: String? = nil
    var text: String? = nil
    var messageId: String? = nil
    var targetId: String? = nil
    var routeMove: Int? = nil
    var muted: Bool? = nil
    var inputRevision: Int? = nil
}

@MainActor
protocol VoiceServiceClient {
    func request(path: String) -> URLRequest
    func state() async throws -> VoiceState
    func action(_ action: VoiceAction) async throws -> VoiceState
}

@MainActor
final class VoiceAPI: VoiceServiceClient {
    let endpoint: URL
    private let token: String
    private let session: URLSession

    init(endpoint: URL, token: String, session: URLSession = URLSession(configuration: .ephemeral, delegate: VoiceRedirectPolicy(), delegateQueue: nil)) throws {
        guard Self.secureOrigin(endpoint), endpoint.user == nil,
              endpoint.password == nil, endpoint.query == nil, endpoint.fragment == nil,
              endpoint.path.isEmpty || endpoint.path == "/" else {
#if os(macOS)
            throw AgenthailAPIError.unavailable("Voice requires Agenthail's loopback address or an HTTPS address.")
#else
            throw AgenthailAPIError.unavailable("Voice requires the paired computer's secure HTTPS address.")
#endif
        }
        self.endpoint = endpoint
        self.token = token
        self.session = session
    }

    // WebKit treats loopback HTTP as a secure context, so the peer page can still capture audio.
    static func secureOrigin(_ url: URL) -> Bool {
        guard let host = url.host?.lowercased(), !host.isEmpty else { return false }
        switch url.scheme?.lowercased() {
        case "https": return true
        case "http": return ["127.0.0.1", "::1", "localhost"].contains(host)
        default: return false
        }
    }

    static func defaultPort(_ scheme: String?) -> Int { scheme?.lowercased() == "http" ? 80 : 443 }

    func request(path: String) -> URLRequest {
        var request = URLRequest(url: endpoint.appendingPathComponent(path))
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        request.cachePolicy = .reloadIgnoringLocalCacheData
        request.timeoutInterval = 30
        return request
    }

    func state() async throws -> VoiceState { try await perform(nil) }
    func action(_ action: VoiceAction) async throws -> VoiceState { try await perform(action) }

    private func perform(_ action: VoiceAction?) async throws -> VoiceState {
        var request = request(path: "api/v1/voice")
        if let action {
            request.httpMethod = "POST"
            request.httpBody = try JSONEncoder().encode(action)
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw AgenthailAPIError.invalidResponse }
        guard (200..<300).contains(http.statusCode) else {
            if AgenthailAPIError.isUnknownRoute(data) { throw AgenthailAPIError.olderHost }
            struct Failure: Decodable { let error: Detail; struct Detail: Decodable { let message: String } }
            let failure = try? JSONDecoder().decode(Failure.self, from: data)
            throw AgenthailAPIError.request(http.statusCode, failure?.error.message ?? "Voice connection failed (\(http.statusCode)).")
        }
        var state = try JSONDecoder().decode(VoiceState.self, from: data)
        guard state.protocol == 1 else { throw AgenthailAPIError.incompatible(state.protocol) }
        state.events = try await pageLog(state)
        return state
    }

    private var log = VoiceLogPages()

    /// Reads the call's log from where this client left off, so a long call
    /// keeps its first lines.
    private func pageLog(_ state: VoiceState) async throws -> [VoiceEvent] {
        guard let attemptId = state.attemptId else { return [] }
        if log.attemptId != attemptId { log = VoiceLogPages(attemptId: attemptId) }
        let newest = state.logSeq ?? 0
        while log.attemptId == attemptId, log.last < newest {
            let after = log.last
            var components = URLComponents(url: endpoint.appendingPathComponent("api/v1/voice/log"), resolvingAgainstBaseURL: false)!
            components.queryItems = [URLQueryItem(name: "attemptId", value: attemptId), URLQueryItem(name: "after", value: String(after)), URLQueryItem(name: "limit", value: "500")]
            var request = URLRequest(url: components.url!)
            request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
            request.cachePolicy = .reloadIgnoringLocalCacheData
            request.timeoutInterval = 30
            let (data, response) = try await session.data(for: request)
            guard let http = response as? HTTPURLResponse else { throw AgenthailAPIError.invalidResponse }
            if http.statusCode == 404 { break }
            guard (200..<300).contains(http.statusCode) else {
                if AgenthailAPIError.isUnknownRoute(data) { throw AgenthailAPIError.olderHost }
                throw AgenthailAPIError.request(http.statusCode, "Voice could not read this call's lines (\(http.statusCode)).")
            }
            let page = try JSONDecoder().decode(VoiceLogPage.self, from: data)
            guard page.attemptId == attemptId, let lastEntry = page.entries.last else { break }
            // Another read may have taken this page while this one waited.
            guard log.attemptId == attemptId, log.last == after else { continue }
            log.events.append(contentsOf: page.entries.map(\.event))
            log.last = lastEntry.seq
        }
        return log.attemptId == attemptId ? log.events : []
    }
}

struct VoiceLogPages {
    var attemptId: String?
    var events: [VoiceEvent] = []
    var last: Int64 = 0
}

struct VoiceLogPage: Decodable {
    let attemptId: String
    let entries: [Entry]
    struct Entry: Decodable {
        let seq: Int64
        let event: VoiceEvent
    }
}

private final class VoiceRedirectPolicy: NSObject, URLSessionTaskDelegate {
    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest, completionHandler: @escaping @Sendable (URLRequest?) -> Void) {
        completionHandler(nil)
    }
}

#if DEBUG
extension VoiceState {
    /// A state with the events a preview or test describes the call with.
    static func withEvents(_ data: Data) throws -> VoiceState {
        struct Described: Decodable { let events: [VoiceEvent]? }
        var state = try JSONDecoder().decode(VoiceState.self, from: data)
        state.events = try JSONDecoder().decode(Described.self, from: data).events ?? []
        return state
    }
}
#endif
