import Foundation

struct LeadNameRefused: Error {}

enum AgenthailAPIError: LocalizedError {
    case unavailable(String)
    case incompatible(Int)
    case invalidResponse
    case request(Int, String)
    case chooseTerminal(Int)
    case requestStale(String, settled: String? = nil)
    case outcomeUnknown(String)
    case historyGap(String)
    case bodyRewritten(String, version: UInt64?)
    case olderHost
    case streamGap
    case streamUnsupported
    case streamClosed

    var errorDescription: String? {
        switch self {
        case .unavailable(let detail): return detail
        case .incompatible: return "Agenthail needs an update before this app can reconnect."
        case .invalidResponse: return "Agenthail returned an invalid response."
        case .request(_, let message): return message
        case .chooseTerminal(let count): return "Open in \(count) terminals. Choose a terminal, then try again."
        case .requestStale(let message, _): return message
        case .outcomeUnknown(let message): return "\(message) The outcome is unknown; check the session before retrying."
        case .historyGap(let message): return message
        case .bodyRewritten(let message, _): return message
        case .olderHost: return "This computer runs an older Agenthail. Update it to use this."
        case .streamGap: return "The live activity history changed. Reloading the current activity."
        case .streamUnsupported: return "This session has no live stream. It refreshes when it changes."
        case .streamClosed: return "The Agenthail event stream disconnected."
        }
    }

    /// The daemon names no code for a write to a conversation open in several
    /// terminals; its message asking for a pin is the contract. A refusal a
    /// pin cannot settle, such as adoption, leaves out the pin and stays as is.
    static func sharedConversationHolders(_ message: String) -> Int? {
        guard let match = message.firstMatch(of: #/is open in (\d+) terminals: .*; send to one with claude:\d+/#) else { return nil }
        return Int(match.1)
    }

    static func isUnknownRoute(_ data: Data?) -> Bool {
        guard let data, let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return false }
        return (object["error"] as? [String: Any])?["code"] as? String == "unknown_route"
    }

    static let disconnectedGuidance = "Agenthail is not connected. Restart it from the menu bar, then refresh."

    static func userMessage(_ error: Error) -> String {
        guard let urlError = error as? URLError else { return error.localizedDescription }
        switch urlError.code {
        case .cannotConnectToHost, .networkConnectionLost, .notConnectedToInternet, .cannotFindHost, .dnsLookupFailed, .timedOut:
            return disconnectedGuidance
        default:
            return error.localizedDescription
        }
    }
}

/// The daemon names the process on the other end of this transport, so the
/// Mac app makes the person's own changes here: the dashboard token, which
/// any agent on the computer can read, does not make them.
protocol PersonTransport: Sendable {
    func personSend(_ method: String, _ target: String, body: Data?, headers: [String: String]) async throws -> (status: Int, body: Data)
}

final class AgenthailAPI: @unchecked Sendable {
    let session: URLSession
    var personTransport: (any PersonTransport)?
    private let baseURL: URL
    private let token: String
    var holderPins = HolderPins.shared
    private let snapshotLock = NSLock()
    private var heldSnapshot: (tag: String, snapshot: DashboardSnapshot)?
    let tagged = TaggedResponses()
    var onRelayFailure: (@Sendable (_ host: String, _ code: String) -> Void)?

    var origin: URL { baseURL }

    init(baseURL: URL, token: String, session: URLSession = .shared) {
        self.session = session
        self.baseURL = baseURL
        self.token = token
    }

#if os(macOS)
    convenience init(session: URLSession = .shared) throws {
        let local = try Self.localDaemon()
        self.init(baseURL: local.baseURL, token: local.token, session: session)
        if Self.environmentDaemon() == nil {
            personTransport = LocalSocketHTTP(path: LocalSocketHTTP.agenthail.path, timeout: 25)
        }
    }

    private static func environmentDaemon() -> (baseURL: URL, token: String)? {
        let environment = ProcessInfo.processInfo.environment
        guard let rawURL = environment["AGENTHAIL_API_URL"], let baseURL = URL(string: rawURL),
              let token = environment["AGENTHAIL_API_TOKEN"], !token.isEmpty else { return nil }
        return (baseURL, token)
    }

    static func localDaemon() throws -> (baseURL: URL, token: String) {
        if let daemon = environmentDaemon() {
            return daemon
        }
        let home = FileManager.default.homeDirectoryForCurrentUser
        let tokenURL = home.appendingPathComponent(".agenthail/dashboard.token")
        let configURL = home.appendingPathComponent(".agenthail/dashboard.json")
        guard let token = try? String(contentsOf: tokenURL, encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines), !token.isEmpty else {
            throw AgenthailAPIError.unavailable("Agenthail is still starting. Try again in a moment.")
        }
        var listen = "127.0.0.1:7412"
        if let data = try? Data(contentsOf: configURL),
           let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
           let configured = object["listen"] as? String,
           !configured.isEmpty {
            listen = configured
        }
        guard let baseURL = URL(string: "http://\(listen)") else {
            throw AgenthailAPIError.unavailable("The Agenthail dashboard address is invalid.")
        }
        return (baseURL, token)
    }
#endif

    static let probeTimeout: TimeInterval = 8

    func version(requiring protocolVersion: Int = 1, timeout: TimeInterval = 25) async throws -> APIVersion {
        let version: APIVersion = try await request("/api/v1/version", method: "GET", body: nil, timeout: timeout)
        guard version.minimumProtocol <= protocolVersion, version.maximumProtocol >= protocolVersion else {
            throw AgenthailAPIError.incompatible(version.protocolVersion)
        }
        return version
    }

    /// A plain snapshot request names the snapshot it last received, and the
    /// daemon answers 304 while that snapshot is still current.
    func snapshot(fresh: Bool = false) async throws -> DashboardSnapshot {
        var request = authorizedRequest(path: "/api/v1/snapshot" + (fresh ? "?fresh=1" : ""))
        let held = fresh ? nil : snapshotLock.withLock { heldSnapshot }
        if let held { request.setValue(held.tag, forHTTPHeaderField: "If-None-Match") }
        let (data, response) = try await session.data(for: request)
        let http = response as? HTTPURLResponse
        if let held, http?.statusCode == 304 { return held.snapshot }
        try validate(response: response, data: data)
        let loaded = try JSONDecoder().decode(DashboardSnapshot.self, from: data)
        let tag = http?.value(forHTTPHeaderField: "ETag")
        snapshotLock.withLock { heldSnapshot = tag.map { (tag: $0, snapshot: loaded) } }
        return loaded
    }

    /// Every direct subagent of a session, including the ones the session list
    /// only counts. A page cursor dies when the catalog changes, so a changed
    /// catalog restarts from the first page.
    func subagents(of parentID: String) async throws -> [SessionState] {
        for _ in 0..<3 {
            do {
                return try await subagentPages(of: parentID)
            } catch AgenthailAPIError.request(409, _) {
                continue
            }
        }
        throw AgenthailAPIError.request(409, "The session list kept changing. Try again.")
    }

    private func subagentPages(of parentID: String) async throws -> [SessionState] {
        var sessions: [SessionState] = []
        var cursor: String?
        repeat {
            var components = URLComponents()
            components.path = "/api/v1/snapshot"
            components.queryItems = [URLQueryItem(name: "parentId", value: parentID), URLQueryItem(name: "limit", value: "200")]
            if let cursor { components.queryItems?.append(URLQueryItem(name: "cursor", value: cursor)) }
            guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
            let page: DashboardSnapshot = try await get(path)
            sessions += page.sessions
            cursor = page.nextCursor
        } while cursor != nil
        return sessions
    }

    func sessionDetail(id: String, includeTimeline: Bool = false, timelineBefore: Int64? = nil, waitForCatchUp: Bool) async throws -> SessionDetail {
        var components = URLComponents()
        components.path = "/api/v1/session"
        components.queryItems = [URLQueryItem(name: "id", value: id), URLQueryItem(name: "limit", value: "20")]
        if includeTimeline { components.queryItems?.append(URLQueryItem(name: "timeline", value: "1")) }
        if let timelineBefore { components.queryItems?.append(URLQueryItem(name: "timelineBefore", value: String(timelineBefore))) }
        if waitForCatchUp { components.queryItems?.append(URLQueryItem(name: "wait", value: "1")) }
        guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
        return try await get(path)
    }

    func sessionMetadata(id: String, allSubagents: Bool = false) async throws -> SessionMetadata {
        var components = URLComponents()
        components.path = "/api/v1/session-metadata"
        components.queryItems = [URLQueryItem(name: "id", value: id)] + (allSubagents ? [URLQueryItem(name: "subagents", value: "all")] : [])
        guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
        return try await get(path)
    }

    func sessionCommands(id: String) async throws -> RuntimeCommands {
        var components = URLComponents()
        components.path = "/api/v1/session-commands"
        components.queryItems = [URLQueryItem(name: "id", value: id)]
        guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
        return try await get(path)
    }

    func sessionFiles(id: String, query: String, limit: Int = 50) async throws -> SessionFiles {
        var components = URLComponents()
        components.path = "/api/v1/session-files"
        components.queryItems = [URLQueryItem(name: "id", value: id), URLQueryItem(name: "q", value: query), URLQueryItem(name: "limit", value: String(limit))]
        guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
        return try await get(path)
    }

    func sessionAttachment(sessionID: String, id: String) async throws -> Data {
        var components = URLComponents()
        components.path = "/api/v1/session-attachment"
        components.queryItems = [URLQueryItem(name: "sessionId", value: sessionID), URLQueryItem(name: "id", value: id)]
        guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
        let (bytes, response) = try await session.bytes(for: authorizedRequest(path: path))
        guard let response = response as? HTTPURLResponse else { throw AgenthailAPIError.invalidResponse }
        guard response.statusCode == 200 else {
            if response.statusCode == 413 { throw AgenthailAPIError.request(413, "This image is too large to display on the device.") }
            if AgenthailAPIError.isUnknownRoute(await Self.errorBody(bytes)) { throw AgenthailAPIError.olderHost }
            throw AgenthailAPIError.request(response.statusCode, HTTPURLResponse.localizedString(forStatusCode: response.statusCode))
        }
        if let length = response.value(forHTTPHeaderField: "Content-Length"), let length = Int(length), length > 10 * 1024 * 1024 {
            throw AgenthailAPIError.request(413, "This image is too large to display on the device.")
        }
        var data = Data()
        for try await byte in bytes {
            if Task.isCancelled { throw CancellationError() }
            data.append(byte)
            if data.count > 10 * 1024 * 1024 { throw AgenthailAPIError.request(413, "This image is too large to display on the device.") }
        }
        return data
    }

    func downloadSentFile(sessionID: String, attachment: SessionAttachment, name: String, cache: SentFileCache = .standard, limit: Int64 = SentFileCache.fileLimit) async throws -> URL {
        if let cached = cache.cached(id: attachment.id, name: name) { return cached }
        let tooLarge = AgenthailAPIError.request(413, "This file is over \(ByteCountFormatter.string(fromByteCount: limit, countStyle: .file)), too large to open here.")
        var components = URLComponents()
        components.path = "/api/v1/session-attachment"
        components.queryItems = [URLQueryItem(name: "sessionId", value: sessionID), URLQueryItem(name: "id", value: attachment.id)]
        guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
        var request = authorizedRequest(path: path)
        request.timeoutInterval = 120
        let (bytes, response) = try await session.bytes(for: request)
        guard let response = response as? HTTPURLResponse else { throw AgenthailAPIError.invalidResponse }
        guard response.statusCode == 200 else {
            if response.statusCode == 413 { throw tooLarge }
            if AgenthailAPIError.isUnknownRoute(await Self.errorBody(bytes)) { throw AgenthailAPIError.olderHost }
            throw AgenthailAPIError.request(response.statusCode, HTTPURLResponse.localizedString(forStatusCode: response.statusCode))
        }
        if let length = response.value(forHTTPHeaderField: "Content-Length"), let length = Int64(length), length > limit { throw tooLarge }
        let temporary = FileManager.default.temporaryDirectory.appendingPathComponent("agenthail-sent-\(UUID().uuidString)")
        guard FileManager.default.createFile(atPath: temporary.path, contents: nil) else { throw AgenthailAPIError.invalidResponse }
        let handle = try FileHandle(forWritingTo: temporary)
        var stored = false
        defer {
            try? handle.close()
            if !stored { try? FileManager.default.removeItem(at: temporary) }
        }
        var buffer = Data()
        buffer.reserveCapacity(64 << 10)
        var total: Int64 = 0
        for try await byte in bytes {
            buffer.append(byte)
            total += 1
            if total > limit { throw tooLarge }
            if buffer.count >= 64 << 10 {
                if Task.isCancelled { throw CancellationError() }
                try handle.write(contentsOf: buffer)
                buffer.removeAll(keepingCapacity: true)
            }
        }
        try handle.write(contentsOf: buffer)
        try handle.close()
        let url = try cache.store(temporary, id: attachment.id, name: name)
        stored = true
        return url
    }

    func uiConfig(device: String, kind: String) async throws -> UIConfig {
        var components = URLComponents()
        components.path = "/api/v1/ui"
        components.queryItems = [URLQueryItem(name: "class", value: kind), URLQueryItem(name: "device", value: device)]
        guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
        return try await get(path)
    }

    func changeUI(_ change: UIChange, device: String, kind: String = "mac") async throws -> UIConfig {
        var components = URLComponents()
        components.path = "/api/v1/ui"
        components.queryItems = [URLQueryItem(name: "class", value: kind), URLQueryItem(name: "device", value: device)]
        guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
        return try await requestEncoded(path, method: "POST", body: change)
    }

    func putTileOrder(_ state: TileOrderState) async throws -> TileWrite {
        struct Reply: Decodable { let tileOrder: TileOrderState }
        var request = authorizedRequest(path: "/api/v1/projects/tiles")
        request.httpMethod = "PUT"
        request.httpBody = try JSONEncoder().encode(state)
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        let (data, response) = try await session.data(for: request)
        if (response as? HTTPURLResponse)?.statusCode == 409, let reply = try? JSONDecoder().decode(Reply.self, from: data) {
            return .stale(reply.tileOrder)
        }
        try validate(response: response, data: data)
        return .saved(try JSONDecoder().decode(Reply.self, from: data).tileOrder)
    }

    func uiLog(limit: Int) async throws -> [UIChangeEntry] {
        let response: UIChangeLog = try await get("/api/v1/ui/log?limit=\(limit)")
        return response.entries
    }

    func uiPresets() async throws -> [UIPreset] {
        let response: UIPresetList = try await get("/api/v1/ui/presets")
        return response.presets
    }

    /// Streams the file, so the daemon can refuse it by name or size before it
    /// is read.
    func uploadBackground(file: URL) async throws -> String {
        var components = URLComponents()
        components.path = "/api/v1/ui/background"
        components.queryItems = [URLQueryItem(name: "name", value: file.lastPathComponent)]
        guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
        var request = authorizedRequest(path: path)
        request.httpMethod = "POST"
        request.timeoutInterval = 120
        request.setValue("application/octet-stream", forHTTPHeaderField: "Content-Type")
        let (body, response) = try await session.upload(for: request, fromFile: file)
        try validate(response: response, data: body)
        return try JSONDecoder().decode(UploadedBackground.self, from: body).path
    }

    func uiBackground(path rel: String) async throws -> Data {
        var components = URLComponents()
        components.path = "/api/v1/ui/background"
        components.queryItems = [URLQueryItem(name: "path", value: rel)]
        guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
        let (data, response) = try await session.data(for: authorizedRequest(path: path))
        try validate(response: response, data: data)
        return data
    }

    func sendInstruction(action: String, sessionID: String, message: String, busyDelivery: String? = nil, author: String? = nil, attachments: [String] = [], idempotencyKey: String? = nil) async throws -> ActionReceipt {
        let body = InstructionRequest(action: action, sessionID: sessionID, message: message, busyDelivery: busyDelivery, author: author, attachments: attachments)
        return try await requestEncoded("/api/v1/actions", method: "POST", body: body, idempotencyKey: idempotencyKey, keepsDelivery: true)
    }

    /// Fixes an instruction's bytes and key, pin included, so that retrying it can only replay it.
    func instructionWire(sessionID: String, message: String, busyDelivery: String? = nil, author: String?, attachments: [String], turnOptions: MessageTurnOptions? = nil, idempotencyKey: String) throws -> ActionWire {
        let body = InstructionRequest(action: "send", sessionID: sessionID, message: message, busyDelivery: busyDelivery, author: author, attachments: attachments, turnOptions: turnOptions)
        let pinned = holderPins.pinned(body: try JSONEncoder().encode(body), key: idempotencyKey)
        return ActionWire(body: pinned.body, key: pinned.key)
    }

    func send(_ wire: ActionWire) async throws -> ActionReceipt {
        var request = authorizedRequest(path: "/api/v1/actions")
        request.httpMethod = "POST"
        request.timeoutInterval = 25
        request.httpBody = wire.body
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue(wire.key, forHTTPHeaderField: "Idempotency-Key")
        let (data, response) = try await session.data(for: request)
        do { try validate(response: response, data: data) } catch { throw KeptDelivery.wrapping(error, body: data) }
        return try JSONDecoder().decode(ActionReceipt.self, from: data)
    }

    func cancelQueued(_ item: QueueState, host: String? = nil) async throws -> CancelledQueueItem {
        var body: [String: Any] = ["action": "queue-cancel", "queueId": item.id]
        if let host { body["host"] = host }
        let response: CancelQueuedResponse = try await post("/api/v1/actions", body: body)
        return CancelledQueueItem(message: response.result?.message ?? item.message, attachments: response.result?.attachments ?? item.attachments)
    }

    func upload(_ attachment: ComposerAttachment, sessionID: String) async throws -> UploadedAttachment {
        if let uploaded = attachment.uploaded { return uploaded }
        var components = URLComponents()
        components.path = "/api/v1/uploads"
        components.queryItems = [URLQueryItem(name: "sessionId", value: sessionID), URLQueryItem(name: "name", value: attachment.name)]
        guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
        var request = authorizedRequest(path: path)
        request.httpMethod = "POST"
        request.timeoutInterval = 120
        request.setValue(attachment.mediaType, forHTTPHeaderField: "Content-Type")
        let (data, response) = try await session.upload(for: request, from: attachment.data)
        try validate(response: response, data: data)
        return try JSONDecoder().decode(UploadResponse.self, from: data).upload
    }

    func upload(_ attachments: [ComposerAttachment], sessionID: String) async throws -> [UploadedAttachment] {
        var uploaded: [UploadedAttachment] = []
        for attachment in attachments {
            uploaded.append(try await upload(attachment, sessionID: sessionID))
        }
        return uploaded
    }

    func sessionOptions(host: String? = nil) async throws -> SessionCreationOptions {
        var components = URLComponents()
        components.path = "/api/v1/session-options"
        if let host { components.queryItems = [URLQueryItem(name: "host", value: host)] }
        guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
        return try await get(path)
    }
    func claudeRootUsage(root: String, host: String? = nil) async throws -> ClaudeRootUsage {
        var components = URLComponents()
        components.path = "/api/v1/session-options/claude-usage"
        components.queryItems = [URLQueryItem(name: "root", value: root)] + (host.map { [URLQueryItem(name: "host", value: $0)] } ?? [])
        guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
        return try await get(path)
    }
    func claudeRootPick(host: String? = nil) async throws -> ClaudeRootPick {
        struct Answer: Decodable { let pick: ClaudeRootPick }
        var components = URLComponents()
        components.path = "/api/v1/session-options/claude-pick"
        components.queryItems = host.map { [URLQueryItem(name: "host", value: $0)] }
        guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
        let answer: Answer = try await get(path)
        return answer.pick
    }
    func usage() async throws -> UsageReport {
        try await get("/api/v1/usage")
    }
    func proxyPreferPlan(_ account: UsageProxyAccountRef, set: ProxyPreferSet, now: Bool) async throws -> ProxyPreferPlan {
        var components = URLComponents()
        components.path = "/api/v1/proxies/prefer"
        components.queryItems = [URLQueryItem(name: "proxy", value: account.proxyId), URLQueryItem(name: "account", value: account.id), URLQueryItem(name: "set", value: set.rawValue), URLQueryItem(name: "now", value: String(now))]
        guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
        return try await request(path, method: "GET", body: nil, timeout: 40)
    }
    func proxyPrefer(_ account: UsageProxyAccountRef, set: ProxyPreferSet, now: Bool, planId: String) async throws -> ProxyPreferResult {
        try await request("/api/v1/proxies/prefer", method: "POST", body: ["proxy": account.proxyId, "account": account.id, "set": set.rawValue, "now": now, "planId": planId], timeout: 40)
    }
    /// Opens a Claude session that runs in a terminal or background job in
    /// Agenthail's host. A refusal the person can act on (busy, or a terminal
    /// process to stop) is an outcome, not an error.
    func adoptSession(id: String, stopTerminal: Bool) async throws -> SessionAdoptOutcome {
        var request = authorizedRequest(path: "/api/v1/actions")
        request.httpMethod = "POST"
        request.timeoutInterval = 150
        request.httpBody = try JSONSerialization.data(withJSONObject: ["action": "session-adopt", "sessionId": id, "stopTerminal": stopTerminal])
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        setIdempotencyHeader(on: &request, path: "/api/v1/actions", method: "POST", key: UUID().uuidString)
        let (data, response) = try await session.data(for: request)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        if let reply = try? JSONDecoder().decode(SessionAdoptReply.self, from: data) {
            if reply.ok == true, let result = reply.result { return .adopted(result) }
            switch reply.error?.code {
            case "session_adopt_needs_consent": return .needsConsent(reply.question ?? "This conversation is open in a terminal. Stop it and open the conversation in Agenthail?")
            case "session_adopt_busy": return .busy(reply.busy ?? reply.error?.message ?? "This session is busy.")
            case "session_adopt_unknown": throw AgenthailAPIError.outcomeUnknown(reply.error?.message ?? "The outcome is unknown.")
            default: break
            }
            if let error = reply.error { throw AgenthailAPIError.request(status, error.message) }
        }
        try validate(response: response, data: data)
        throw AgenthailAPIError.invalidResponse
    }

    func activeQueue(sessionID: String? = nil, host: String? = nil, timeout: TimeInterval = 25) async throws -> [QueueState] {
        let page: QueuePage = try await request(try Self.listPath("/api/v1/queue", ["sessionId": sessionID, "host": host]), method: "GET", body: nil, timeout: timeout)
        return page.items
    }

    func decisions(host: String? = nil, timeout: TimeInterval = 25) async throws -> DecisionsPage {
        try await request(try Self.listPath("/api/v1/decisions", ["host": host]), method: "GET", body: nil, timeout: timeout)
    }

    func inbox(host: String? = nil, before: Int64? = nil, timeout: TimeInterval = 25) async throws -> InboxMessagePage {
        try await request(try Self.listPath("/api/v1/inbox", ["host": host, "before": before.map(String.init)]), method: "GET", body: nil, timeout: timeout)
    }

    private static func listPath(_ path: String, _ values: [String: String?]) throws -> String {
        var components = URLComponents()
        components.path = path
        let items = values.compactMap { name, value in value.map { URLQueryItem(name: name, value: $0) } }.sorted { $0.name < $1.name }
        components.queryItems = items.isEmpty ? nil : items
        guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
        return path
    }

    func queueItem(id: Int64, host: String? = nil, timeout: TimeInterval = 25) async throws -> QueueState? {
        let page: QueuePage = try await request(try Self.listPath("/api/v1/queue", ["id": String(id), "host": host]), method: "GET", body: nil, timeout: timeout)
        return page.items.first
    }

    func nameSession(id: String, alias: String) async throws {
        var request = authorizedRequest(path: "/api/v1/actions")
        request.httpMethod = "POST"
        request.httpBody = try JSONSerialization.data(withJSONObject: ["action": "alias", "sessionId": id, "alias": alias])
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        setIdempotencyHeader(on: &request, path: "/api/v1/actions", method: "POST", key: nil)
        let (data, response) = try await session.data(for: request)
        // On an empty name the daemon's plain conflict is only a lead's name; a host answers with its own code.
        if alias.isEmpty, (response as? HTTPURLResponse)?.statusCode == 409,
           let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
           (object["error"] as? [String: Any])?["code"] as? String == "conflict" {
            throw LeadNameRefused()
        }
        try validate(response: response, data: data)
    }

    func creationModels(surface: String, host: String? = nil) async throws -> [ModelOption] {
        var components = URLComponents()
        components.path = "/api/v1/models"
        components.queryItems = [URLQueryItem(name: "surface", value: surface)] + (host.map { [URLQueryItem(name: "host", value: $0)] } ?? [])
        guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
        let response: CreationModels = try await get(path)
        return response.models
    }

    static func creationBody(surface: String, message: String, cwd: String, model: String, alias: String = "", launch: LaunchSettings = .init(), codex: CodexCreationSettings = .init(), claude: ClaudeCreationSettings = .init(), launcher: LauncherOption? = nil, host: String? = nil) throws -> Data {
        if launcher?.isTerminal == true && (!launch.isEmpty || !codex.isEmpty || !claude.fields.filter({ $0.key != "configRoot" }).isEmpty) {
            throw AgenthailAPIError.unavailable("Terminal sessions do not support advanced launch settings.")
        }
        var body: [String: Any] = ["action": surface == "notion" ? "notion-create" : "session-create", "surface": surface, "message": message, "cwd": cwd, "model": model]
        if !alias.isEmpty { body["alias"] = alias }
        if let launcher { body["launcher"] = launcher.id }
        if let host { body["host"] = host }
        if surface == "codex" {
            if let effort = launch.effort { body["effort"] = effort }
            if let mode = launch.mode { body["mode"] = mode.rawValue }
            body.merge(codex.fields) { _, value in value }
        } else if surface == "claude" {
            body.merge(claude.fields) { _, value in value }
        } else if surface != "notion", !claude.permissionMode.isEmpty {
            body["permissionMode"] = claude.permissionMode
        }
        return try JSONSerialization.data(withJSONObject: body, options: .sortedKeys)
    }

    func createSession(surface: String, message: String, cwd: String, model: String, launch: LaunchSettings = .init(), claude: ClaudeCreationSettings = .init(), launcher: LauncherOption? = nil, host: String? = nil, idempotencyKey: String? = nil, failureReceipts: Bool = false) async throws -> SessionCreationReceipt {
        try await createSession(body: Self.creationBody(surface: surface, message: message, cwd: cwd, model: model, launch: launch, claude: claude, launcher: launcher, host: host), idempotencyKey: idempotencyKey, failureReceipts: failureReceipts)
    }

    func createSession(body: Data, idempotencyKey: String? = nil, failureReceipts: Bool = false) async throws -> SessionCreationReceipt {
        var request = authorizedRequest(path: "/api/v1/actions")
        request.httpMethod = "POST"
        request.timeoutInterval = 65
        request.httpBody = body
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        setIdempotencyHeader(on: &request, path: "/api/v1/actions", method: "POST", key: idempotencyKey)
        let (data, response) = try await session.data(for: request)
        if failureReceipts, let http = response as? HTTPURLResponse, !(200..<300).contains(http.statusCode),
           let receipt = try? JSONDecoder().decode(SessionCreationReceipt.self, from: data), receipt.error != nil {
            return receipt
        }
        try validate(response: response, data: data)
        return try JSONDecoder().decode(SessionCreationReceipt.self, from: data)
    }

    func searchSessions(query: String) async throws -> SessionSearchResponse {
        var components = URLComponents()
        components.path = "/api/v1/search"
        components.queryItems = [URLQueryItem(name: "surface", value: "codex"), URLQueryItem(name: "q", value: query)]
        guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
        return try await request(path, method: "GET", body: nil, timeout: 40)
    }

    func prompts(sessionID: String? = nil, query: String = "", before: String? = nil, limit: Int = 50, host: String? = nil) async throws -> PromptsPage {
        var components = URLComponents()
        components.path = "/api/v1/prompts"
        components.queryItems = [URLQueryItem(name: "limit", value: String(limit))]
            + (sessionID.map { [URLQueryItem(name: "sessionId", value: $0)] } ?? [])
            + (query.isEmpty ? [] : [URLQueryItem(name: "q", value: query)])
            + (before.map { [URLQueryItem(name: "before", value: $0)] } ?? [])
            + (host.map { [URLQueryItem(name: "host", value: $0)] } ?? [])
        guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
        return try await get(path)
    }

    func devices() async throws -> [DeviceState] {
        let response: DeviceListResponse = try await get("/api/v1/devices")
        return response.devices
    }

    func settings() async throws -> DashboardSettingsState {
        try await get("/api/v1/settings")
    }

    func notificationPreferences() async throws -> [NotificationPreferenceState] {
        let response: NotificationPreferencesResponse = try await get("/api/v1/notification-preferences")
        return response.preferences
    }

    func setNotificationPreference(_ id: String, to value: Bool) async throws -> [NotificationPreferenceState] {
        let response: NotificationPreferencesResponse = try await request("/api/v1/notification-preferences", method: "PUT", body: ["id": id, "value": value])
        return response.preferences
    }

    func setPersonName(_ name: String) async throws {
        let _: EmptyResponse = try await request("/api/v1/settings", method: "POST", body: ["action": "person-name", "personName": name])
    }

    func claudeRemoteControl() async throws -> ClaudeRemoteControlState {
        try await get("/api/v1/claude/remote-control")
    }

    func setClaudeRemoteControl(root: String, atStartup: Bool) async throws -> ClaudeRemoteControlState {
        try await post("/api/v1/claude/remote-control", body: ["root": root, "atStartup": atStartup])
    }

    func updateDashboardConfig(codexRecentHours: Int? = nil, busyDelivery: String? = nil) async throws {
        var body: [String: Any] = ["action": "dashboard-config"]
        if let codexRecentHours { body["codexRecentHours"] = codexRecentHours }
        if let busyDelivery { body["busyDelivery"] = busyDelivery }
        let _: EmptyResponse = try await request("/api/v1/settings", method: "POST", body: body)
    }

    func setClaudeDefaultRoot(_ name: String) async throws {
        let _: EmptyResponse = try await request("/api/v1/settings", method: "POST", body: ["action": "claude-default-root", "claudeDefaultRoot": name])
    }

    func setAgentMode(_ agent: String, mode: String) async throws {
        let _: EmptyResponse = try await request("/api/v1/settings", method: "POST", body: ["action": "agent-mode", "agent": agent, "mode": mode])
    }

    func setResumeAfterLimit(_ enabled: Bool) async throws {
        let _: EmptyResponse = try await request("/api/v1/settings", method: "POST", body: ["action": "resume-after-limit", "resumeAfterLimit": enabled])
    }

    func setMoveAfterLimit(_ enabled: Bool) async throws {
        let _: EmptyResponse = try await request("/api/v1/settings", method: "POST", body: ["action": "move-after-limit", "moveAfterLimit": enabled])
    }

    func updateSettings(action: String) async throws {
        let timeout: TimeInterval = action == "notifications-enable" ? 130 : 25
        let _: EmptyResponse = try await request("/api/v1/settings", method: "POST", body: ["action": action], timeout: timeout)
    }

    func history(before: Int64 = 0, kind: String = "", query: String = "", limit: Int = 25) async throws -> HistoryPageResponse {
        var components = URLComponents()
        components.path = "/api/v1/history"
        components.queryItems = [URLQueryItem(name: "limit", value: String(limit))]
        if before > 0 { components.queryItems?.append(URLQueryItem(name: "before", value: String(before))) }
        if !kind.isEmpty { components.queryItems?.append(URLQueryItem(name: "kind", value: kind)) }
        if !query.isEmpty { components.queryItems?.append(URLQueryItem(name: "q", value: query)) }
        guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
        return try await get(path)
    }

    func createPairing(name: String) async throws -> PairingResponse {
        try await personRequest("/api/v1/pairings", method: "POST", body: JSONSerialization.data(withJSONObject: ["name": name, "scopes": ["read", "control"]]))
    }

    func claudeCompactSettings() async throws -> ClaudeCompactResponse {
        try await get("/api/v1/claude/compact-settings")
    }

    func saveClaudeCompactSettings(_ body: [String: Any]) async throws -> ClaudeCompactRoot {
        try await post("/api/v1/claude/compact-settings", body: body)
    }

    func agentRoles(timeout: TimeInterval = 25) async throws -> AgentRolesView {
        try await request("/api/v1/agents", method: "GET", body: nil, timeout: timeout)
    }

    func changeAgentRole(_ request: AgentRoleRequest, timeout: TimeInterval = 25) async throws -> AgentRolesView {
        try await requestEncoded("/api/v1/agents", method: "POST", body: request, timeout: timeout)
    }

    func pairingStatus(id: String) async throws -> PairingStatusResponse {
        try await get(try Self.pairingPath(id: id))
    }

    func cancelPairing(id: String) async throws -> PairingStatusResponse {
        try await personRequest(try Self.pairingPath(id: id), method: "DELETE", body: nil)
    }

    private static func pairingPath(id: String) throws -> String {
        var components = URLComponents()
        components.path = "/api/v1/pairings"
        components.queryItems = [URLQueryItem(name: "id", value: id)]
        guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
        return path
    }

    func createLoginLink(remote: Bool) async throws -> LoginLinkResponse {
        try await personRequest("/api/v1/dashboard/login-links", method: "POST", body: JSONSerialization.data(withJSONObject: ["remote": remote]))
    }

    static func completePairing(endpoint: URL, secret: String, name: String, session: URLSession = .shared) async throws -> PairedDeviceResponse {
        var request = URLRequest(url: URL(string: "/api/v1/pair", relativeTo: endpoint)!)
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try JSONSerialization.data(withJSONObject: ["secret": secret, "name": name])
        request.timeoutInterval = 25
        let (data, response) = try await session.data(for: request)
        guard let response = response as? HTTPURLResponse else { throw AgenthailAPIError.invalidResponse }
        guard (200..<300).contains(response.statusCode) else {
            if AgenthailAPIError.isUnknownRoute(data) { throw AgenthailAPIError.olderHost }
            let message = (try? JSONSerialization.jsonObject(with: data) as? [String: Any])
                .flatMap { $0["error"] as? [String: String] }?["message"] ?? "Pairing failed."
            throw AgenthailAPIError.request(response.statusCode, message)
        }
        return try JSONDecoder().decode(PairedDeviceResponse.self, from: data)
    }

    func permissions() async throws -> PermissionsState {
        try await get("/api/v1/permissions")
    }

    func requestPermissions() async throws {
        let _: PermissionsRequestResponse = try await post("/api/v1/permissions/request", body: [:])
    }

    func signin() async throws -> SigninState {
        try await get("/api/v1/signin")
    }

    func addSigninProfile(browser: String, profile: String, label: String) async throws -> SigninProfileState? {
        let response: SigninProfileResponse = try await post("/api/v1/signin/profiles", body: ["browser": browser, "profile": profile, "label": label])
        return response.profile
    }

    func bindSignin(consumer: String, choice: String) async throws -> SigninConsumerState {
        try await request("/api/v1/signin/bindings", method: "PUT", body: ["consumer": consumer, "profileId": choice])
    }

    func removeSigninProfile(id: String) async throws {
        var components = URLComponents()
        components.path = "/api/v1/signin/profiles"
        components.queryItems = [URLQueryItem(name: "id", value: id)]
        guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
        let _: SigninProfileResponse = try await request(path, method: "DELETE", body: nil)
    }

    func revokeDevice(id: String) async throws {
        let _: EmptyResponse = try await personRequest("/api/v1/devices", method: "DELETE", body: JSONSerialization.data(withJSONObject: ["id": id]))
    }

    func configurePush(installationID: String, credential: String) async throws {
        let _: EmptyResponse = try await request("/api/v1/device/push", method: "PUT", body: ["installationId": installationID, "credential": credential])
    }

    func removePush() async throws {
        let _: EmptyResponse = try await request("/api/v1/device/push", method: "DELETE", body: nil)
    }

    func revokeCurrentDevice() async throws {
        let _: EmptyResponse = try await request("/api/v1/device", method: "DELETE", body: nil)
    }

    func action(_ action: String, sessionID: String? = nil, message: String? = nil, model: String? = nil, queueID: Int64? = nil, channel: String? = nil, targetID: String? = nil, fromID: String? = nil, toID: String? = nil, pattern: String? = nil, once: Bool? = nil, handoff: String? = nil, relayID: Int64? = nil, author: String? = nil, host: String? = nil, idempotencyKey: String? = nil) async throws {
        var body: [String: Any] = ["action": action]
        if let host { body["host"] = host }
        if let sessionID { body["sessionId"] = sessionID }
        if let message { body["message"] = message }
        if let model { body["model"] = model }
        if let queueID { body["queueId"] = queueID }
        if let channel { body["channel"] = channel }
        if let targetID { body["targetId"] = targetID }
        if let fromID { body["fromId"] = fromID }
        if let toID { body["toId"] = toID }
        if let pattern { body["pattern"] = pattern }
        if let once { body["once"] = once }
        if let handoff { body["handoff"] = handoff }
        if let relayID { body["relayId"] = relayID }
        if let author { body["author"] = author }
        let _: EmptyResponse = try await post("/api/v1/actions", body: body, idempotencyKey: idempotencyKey)
    }

    func workCleanReply(_ body: [String: Any], idempotencyKey: String) async throws -> WorkCleanReply {
        try await post("/api/v1/actions", body: body, idempotencyKey: idempotencyKey)
    }

    func channelSend(_ channel: String, message: String, idempotencyKey: String, exceptHosts: [String] = []) async throws -> ChannelSendResult {
        let path = "/api/v1/actions"
        var request = authorizedRequest(path: path)
        request.httpMethod = "POST"
        var body: [String: Any] = ["action": "channel-send", "channel": channel, "message": message, "author": "person"]
        if !exceptHosts.isEmpty { body["exceptHosts"] = exceptHosts }
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        setIdempotencyHeader(on: &request, path: path, method: "POST", key: idempotencyKey)
        let (data, response) = try await session.data(for: request)
        if (response as? HTTPURLResponse)?.statusCode == 409, let partial = try? JSONDecoder().decode(ChannelSendResult.self, from: data), !partial.recipients.isEmpty || !(partial.hosts ?? []).isEmpty {
            return partial
        }
        try validate(response: response, data: data)
        return try JSONDecoder().decode(ChannelSendResult.self, from: data)
    }

    func control(_ action: String, sessionID: String, message: String? = nil, model: String? = nil) async throws -> DeliveryReceipt? {
        var body: [String: Any] = ["action": action, "sessionId": sessionID]
        if let message { body["message"] = message }
        if let model { body["model"] = model }
        let response: ActionReceipt = try await post("/api/v1/actions", body: body)
        return response.result
    }

    func moveToAccount(sessionID: String, root: String) async throws {
        let _: EmptyResponse = try await post("/api/v1/actions", body: ["action": "limit-move", "sessionId": sessionID, "configRoot": root])
    }

    func requests(sessionID: String) async throws -> SessionRequests {
        var components = URLComponents()
        components.path = "/api/v1/requests"
        components.queryItems = [URLQueryItem(name: "sessionId", value: sessionID)]
        guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
        return try await get(path)
    }

    /// Answers one open request. A request that was already answered or has
    /// expired fails with status 409.
    func respond(sessionID: String, requestID: String, decision: RequestDecision) async throws -> String {
        let response: RespondResponse = try await personRequest("/api/v1/actions", method: "POST", body: JSONEncoder().encode(RespondRequest(sessionId: sessionID, requestId: requestID, decision: decision)))
        return response.result.outcome
    }

    func withdrawRequest(sessionID: String, requestID: String) async throws {
        let _: EmptyResponse = try await post("/api/v1/actions", body: ["action": "request-withdraw", "sessionId": sessionID, "requestId": requestID])
    }

    func dismissDecision(sessionID: String, workItem: String?, requestID: String?, host: String? = nil) async throws {
        var body: [String: Any] = ["action": "dismiss-decision", "sessionId": sessionID]
        if let workItem { body["workItem"] = workItem }
        if let host { body["host"] = host }
        if let requestID { body["requestId"] = requestID }
        let _: EmptyResponse = try await personRequest("/api/v1/actions", method: "POST", body: JSONSerialization.data(withJSONObject: body))
    }

    func workReview(ledgerKey: String, workItems: [String], verdict: ReviewVerdict, submits: [String: Int]? = nil, note: String? = nil, host: String? = nil) async throws {
        var body: [String: Any] = ["action": "work-review", "ledgerKey": ledgerKey, "workItems": workItems, "verdict": verdict.rawValue]
        if let submits { body["submits"] = submits }
        if let note { body["note"] = note }
        if let host { body["host"] = host }
        let _: EmptyResponse = try await post("/api/v1/actions", body: body, idempotencyKey: UUID().uuidString)
    }

    func acknowledgeLeadReplacement(_ id: Int64) async throws {
        let _: EmptyResponse = try await post("/api/v1/actions", body: ["action": "lead-replacement-ack", "replacementId": id])
    }

    func setTurnSetting(sessionID: String, key: String, value: String) async throws {
        let _: EmptyResponse = try await post("/api/v1/actions", body: ["action": "turn-setting", "sessionId": sessionID, "setting": key, "value": value])
    }

    func projectAction(_ action: String, projectID: String) async throws {
        let _: EmptyResponse = try await projectRequest(["action": action, "projectId": projectID])
    }

    func projectSetting(projectID: String, setting: String, value: String) async throws {
        let _: EmptyResponse = try await projectRequest(["action": "project-setting", "projectId": projectID, "setting": setting, "value": value])
    }

    func addProject(path: String, title: String? = nil, host: String? = nil) async throws -> (project: ProjectIdentity?, created: Bool) {
        var body: [String: Any] = ["action": "project-add", "path": path]
        if let title, !title.isEmpty { body["title"] = title }
        if let host { body["host"] = host }
        let response: ProjectAddResponse = try await projectRequest(body)
        return (response.project, response.created ?? true)
    }

    func renameProject(_ projectID: String, title: String) async throws {
        let _: EmptyResponse = try await projectRequest(["action": "project-rename", "projectId": projectID, "title": title])
    }

    func makeLead(sessionID: String, replace: Bool) async throws -> ProjectLead {
        var body: [String: Any] = ["action": "coordinator-set", "sessionId": sessionID]
        if replace { body["replace"] = true }
        let response: LeadResponse = try await projectRequest(body)
        return response.coordinator
    }

    func startLead(surface: String, folder: String, host: String?, name: String?, replace: Bool) async throws -> ProjectLead {
        var body: [String: Any] = ["action": "coordinator-new", "surface": surface, "cwd": folder]
        if let host { body["host"] = host }
        if let name, !name.isEmpty { body["name"] = name }
        if replace { body["replace"] = true }
        let response: LeadResponse = try await projectRequest(body)
        return response.coordinator
    }

    func clearLead(projectID: String) async throws {
        let _: EmptyResponse = try await projectRequest(["action": "coordinator-clear", "projectId": projectID])
    }

    private func projectRequest<T: Decodable>(_ body: [String: Any]) async throws -> T {
        var request = authorizedRequest(path: "/api/v1/actions")
        request.httpMethod = "POST"
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        setIdempotencyHeader(on: &request, path: "/api/v1/actions", method: "POST", key: nil)
        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw AgenthailAPIError.invalidResponse }
        guard (200..<300).contains(http.statusCode) else {
            if AgenthailAPIError.isUnknownRoute(data) { throw AgenthailAPIError.olderHost }
            throw ProjectActionError(status: http.statusCode, data: data)
        }
        if T.self == EmptyResponse.self { return EmptyResponse() as! T }
        return try JSONDecoder().decode(T.self, from: data)
    }

    func postAction<Body: Encodable, Response: Decodable>(_ body: Body, idempotencyKey: String? = nil) async throws -> Response {
        try await requestEncoded("/api/v1/actions", method: "POST", body: body, idempotencyKey: idempotencyKey)
    }

    func streamEvents(after: UInt64, onConnected: @escaping @Sendable () async -> Void, onLine: @escaping @Sendable () -> Void = {}, onEvent: @escaping @Sendable (AgenthailEvent) async -> Void) async throws {
        var request = authorizedRequest(path: "/api/v1/events")
        request.setValue(String(after), forHTTPHeaderField: "Last-Event-ID")
        let (bytes, response) = try await session.bytes(for: request)
        try await validateStream(response: response, bytes: bytes)
        await onConnected()
        try await Self.readEvents(bytes, as: AgenthailEvent.self, onLine: onLine) { event in
            await onEvent(event)
            return true
        }
        if !Task.isCancelled { throw AgenthailAPIError.streamClosed }
    }

    func streamSession(id: String, after: UInt64, onConnected: @escaping @Sendable () async -> Void, onEvent: @escaping @Sendable (SessionStreamEvent) async -> Void) async throws {
        var components = URLComponents()
        components.path = "/api/v1/session-stream"
        components.queryItems = [URLQueryItem(name: "id", value: id), URLQueryItem(name: "after", value: String(after))]
        guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
        var request = authorizedRequest(path: path)
        request.setValue(String(after), forHTTPHeaderField: "Last-Event-ID")
        let (bytes, response) = try await session.bytes(for: request)
        try await validateStream(response: response, bytes: bytes)
        await onConnected()
        var rebuild = SessionStreamRebuild()
        try await Self.readEvents(bytes, as: SessionStreamWire.self) { wire in
            switch rebuild.apply(wire) {
            case .row(let event):
                await onEvent(event)
                return true
            case .skip:
                return true
            case .resync:
                return false
            }
        }
        if !Task.isCancelled { throw AgenthailAPIError.streamClosed }
    }

    func ledgerReadyCount(projectID: String) async throws -> (ledgerKey: String, ready: Int) {
        struct Page: Decodable {
            let projectKey: String
            let total: Int
        }
        var components = URLComponents()
        components.path = "/api/v1/ledger"
        components.queryItems = [URLQueryItem(name: "projectKey", value: projectID), URLQueryItem(name: "view", value: "backlog"), URLQueryItem(name: "ready", value: "true"), URLQueryItem(name: "limit", value: "1")]
        guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
        let page: Page = try await get(path)
        return (page.projectKey, page.total)
    }

    func streamLedgerChanges(onEvent: @escaping @Sendable (LedgerChange) async -> Void) async throws {
        let request = authorizedRequest(path: "/api/v1/ledger/events")
        let (bytes, response) = try await session.bytes(for: request)
        try await validateStream(response: response, bytes: bytes)
        try await Self.readEvents(bytes, as: LedgerChange.self) { change in
            await onEvent(change)
            return true
        }
        if !Task.isCancelled { throw AgenthailAPIError.streamClosed }
    }

    func sessionStreamBody(id: String, ref: String, start: Int = 0, end: Int? = nil, version: UInt64? = nil) async throws -> SessionStreamBody {
        var components = URLComponents()
        components.path = "/api/v1/session-stream-body"
        var query = [URLQueryItem(name: "id", value: id), URLQueryItem(name: "ref", value: ref), URLQueryItem(name: "start", value: String(start))]
        if let end { query.append(URLQueryItem(name: "end", value: String(end))) }
        if let version { query.append(URLQueryItem(name: "version", value: String(version))) }
        components.queryItems = query
        guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
        return try await get(path)
    }

    func streamCatalog(after: UInt64, onConnected: @escaping @Sendable () async -> Void, onEvent: @escaping @Sendable (CatalogStreamEvent) async -> Void) async throws {
        var components = URLComponents()
        components.path = "/api/v1/catalog-events"
        components.queryItems = [URLQueryItem(name: "after", value: String(after))]
        guard let path = components.string else { throw AgenthailAPIError.invalidResponse }
        var request = authorizedRequest(path: path)
        request.setValue(String(after), forHTTPHeaderField: "Last-Event-ID")
        let (bytes, response) = try await session.bytes(for: request)
        try await validateStream(response: response, bytes: bytes)
        await onConnected()
        try await Self.readEvents(bytes, as: CatalogStreamEvent.self) { event in
            await onEvent(event)
            return true
        }
        if !Task.isCancelled { throw AgenthailAPIError.streamClosed }
    }

    private func get<T: Decodable>(_ path: String) async throws -> T {
        try await request(path, method: "GET", body: nil)
    }

    /// Sends a change that is the person's over the person transport when
    /// there is one; a paired device's token proves the person by itself.
    private func personRequest<T: Decodable>(_ path: String, method: String, body: Data?) async throws -> T {
        guard let personTransport else {
            var request = authorizedRequest(path: path)
            request.httpMethod = method
            if let body {
                request.httpBody = body
                request.setValue("application/json", forHTTPHeaderField: "Content-Type")
            }
            setIdempotencyHeader(on: &request, path: path, method: method, key: nil)
            let (data, response) = try await session.data(for: request)
            try validate(response: response, data: data)
            return try Self.decoded(data)
        }
        var body = body
        var headers: [String: String] = [:]
        if method == "POST", path == "/api/v1/actions" {
            var key = UUID().uuidString
            if let sent = body { (body, key) = holderPins.pinned(body: sent, key: key) }
            headers["Idempotency-Key"] = key
        }
        let reply = try await personTransport.personSend(method, path, body: body, headers: headers)
        guard let url = URL(string: path, relativeTo: baseURL),
              let response = HTTPURLResponse(url: url, statusCode: reply.status, httpVersion: "HTTP/1.1", headerFields: nil) else {
            throw AgenthailAPIError.invalidResponse
        }
        try validate(response: response, data: reply.body)
        return try Self.decoded(reply.body)
    }

    private static func decoded<T: Decodable>(_ data: Data) throws -> T {
        if T.self == EmptyResponse.self {
            return EmptyResponse() as! T
        }
        return try JSONDecoder().decode(T.self, from: data)
    }

    private func post<T: Decodable>(_ path: String, body: [String: Any], idempotencyKey: String? = nil) async throws -> T {
        try await request(path, method: "POST", body: body, idempotencyKey: idempotencyKey)
    }

    private func requestEncoded<T: Decodable, Body: Encodable>(_ path: String, method: String, body: Body, timeout: TimeInterval = 25, idempotencyKey: String? = nil, keepsDelivery: Bool = false) async throws -> T {
        var request = authorizedRequest(path: path)
        request.httpMethod = method
        request.timeoutInterval = timeout
        request.httpBody = try JSONEncoder().encode(body)
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        setIdempotencyHeader(on: &request, path: path, method: method, key: idempotencyKey)
        let (data, response) = try await session.data(for: request)
        do { try validate(response: response, data: data) } catch where keepsDelivery { throw KeptDelivery.wrapping(error, body: data) }
        return try JSONDecoder().decode(T.self, from: data)
    }

    private func request<T: Decodable>(_ path: String, method: String, body: [String: Any]?, timeout: TimeInterval = 25, idempotencyKey: String? = nil) async throws -> T {
        var request = authorizedRequest(path: path)
        request.httpMethod = method
        request.timeoutInterval = timeout
        if let body {
            request.httpBody = try JSONSerialization.data(withJSONObject: body)
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        setIdempotencyHeader(on: &request, path: path, method: method, key: idempotencyKey)
        let (data, response) = try await session.data(for: request)
        try validate(response: response, data: data)
        if T.self == EmptyResponse.self {
            return EmptyResponse() as! T
        }
        return try JSONDecoder().decode(T.self, from: data)
    }

    func authorizedRequest(path: String) -> URLRequest {
        var request = URLRequest(url: URL(string: path, relativeTo: baseURL)!)
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.timeoutInterval = 25
        return request
    }

    private func setIdempotencyHeader(on request: inout URLRequest, path: String, method: String, key: String?) {
        guard method == "POST", path == "/api/v1/actions" else { return }
        var key = key ?? UUID().uuidString
        if let body = request.httpBody {
            (request.httpBody, key) = holderPins.pinned(body: body, key: key)
        }
        request.setValue(key, forHTTPHeaderField: "Idempotency-Key")
    }

    // Lines are split here because AsyncBytes.lines drops the blank lines that end server-sent events.
    private static func readEvents<Event: Decodable>(_ bytes: URLSession.AsyncBytes, as type: Event.Type, onLine: () -> Void = {}, onEvent: (Event) async -> Bool) async throws {
        var parser = ServerSentEventParser()
        var line: [UInt8] = []
        for try await byte in bytes {
            guard byte == UInt8(ascii: "\n") else {
                if line.isEmpty { onLine() }
                line.append(byte)
                continue
            }
            if Task.isCancelled { return }
            onLine()
            if line.last == UInt8(ascii: "\r") { line.removeLast() }
            if let data = parser.consume(String(decoding: line, as: UTF8.self)), let event = try? JSONDecoder().decode(type, from: Data(data.utf8)) {
                guard await onEvent(event) else { return }
            }
            line.removeAll(keepingCapacity: true)
        }
    }

    private func validateStream(response: URLResponse, bytes: URLSession.AsyncBytes) async throws {
        guard let http = response as? HTTPURLResponse, !(200..<300).contains(http.statusCode) else { return }
        let body = await Self.errorBody(bytes)
        if http.statusCode == 409 { throw Self.streamConflict(body) }
        try validate(response: response, data: body)
    }

    private static func errorBody(_ bytes: URLSession.AsyncBytes) async -> Data {
        let task = bytes.task
        let deadline = Task {
            try? await Task.sleep(for: .seconds(2))
            task.cancel()
        }
        defer { deadline.cancel() }
        var data = Data()
        do {
            for try await byte in bytes {
                data.append(byte)
                if data.count >= 16 * 1024 { break }
            }
        } catch {}
        return data
    }

    static func streamConflict(_ data: Data) -> AgenthailAPIError {
        let error = (try? JSONSerialization.jsonObject(with: data) as? [String: Any])?["error"] as? [String: Any]
        switch error?["code"] as? String {
        case "stream_gap": return .streamGap
        case "stream_unsupported": return .streamUnsupported
        default: return .request(409, error?["message"] as? String ?? HTTPURLResponse.localizedString(forStatusCode: 409))
        }
    }

    func validate(response: URLResponse, data: Data?) throws {
        guard let response = response as? HTTPURLResponse else { throw AgenthailAPIError.invalidResponse }
        guard (200..<300).contains(response.statusCode) else {
            var message = HTTPURLResponse.localizedString(forStatusCode: response.statusCode)
            if let data, let text = String(data: data, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines),
               !text.isEmpty, text.count <= 500, !text.hasPrefix("{"), !text.hasPrefix("<") {
                message = text
            }
            if AgenthailAPIError.isUnknownRoute(data) { throw AgenthailAPIError.olderHost }
            if let data, let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
                if let code = (object["error"] as? [String: Any])?["code"] as? String, ["host_unreachable", "host_outcome_unknown"].contains(code),
                   let host = object["host"] as? String {
                    onRelayFailure?(host, code)
                }
                if let error = object["error"] as? [String: String], let detail = error["message"] {
                    message = detail
                }
                if let error = object["error"] as? [String: Any], ["create_unknown", "action_outcome_unknown", "session_operation_unknown", "session_adopt_unknown", "move_outcome_unknown"].contains(error["code"] as? String ?? "") {
                    throw AgenthailAPIError.outcomeUnknown(message)
                }
                if let error = object["error"] as? [String: Any], error["code"] as? String == "control_failed",
                   (object["result"] as? [String: Any])?["evidence"] as? String == "unknown" {
                    throw AgenthailAPIError.outcomeUnknown(message)
                }
                if let error = object["error"] as? [String: Any], error["code"] as? String == "host_outcome_unknown" {
                    throw AgenthailAPIError.outcomeUnknown(message)
                }
                if let error = object["error"] as? [String: Any], error["code"] as? String == "stale" {
                    throw AgenthailAPIError.requestStale(message, settled: object["settled"] as? String)
                }
                if let error = object["error"] as? [String: Any], error["code"] as? String == "body_rewritten" {
                    throw AgenthailAPIError.bodyRewritten(message, version: (object["version"] as? NSNumber)?.uint64Value)
                }
                if let error = object["error"] as? [String: Any], error["code"] as? String == "history_gap" {
                    throw AgenthailAPIError.historyGap("The oldest activity is no longer retained. Current activity is still available here; no new session is needed.")
                }
            }
            if response.statusCode == 409, let count = AgenthailAPIError.sharedConversationHolders(message) {
                throw AgenthailAPIError.chooseTerminal(count)
            }
            throw AgenthailAPIError.request(response.statusCode, message)
        }
    }

}

private struct RespondRequest: Encodable {
    let action = "respond"
    let sessionId: String
    let requestId: String
    let decision: RequestDecision
}

private struct RespondResponse: Decodable {
    struct Result: Decodable { let outcome: String }
    let result: Result
}

struct ServerSentEventParser {
    private var data: [String] = []

    mutating func consume(_ line: String) -> String? {
        if line.isEmpty {
            defer { data.removeAll() }
            return data.isEmpty ? nil : data.joined(separator: "\n")
        }
        guard line.hasPrefix("data:") else { return nil }
        let value = line.dropFirst(5)
        data.append(String(value.first == " " ? value.dropFirst() : value))
        return nil
    }
}

struct ActionWire: Codable, Equatable, Sendable {
    let body: Data
    let key: String
}

private struct InstructionRequest: Encodable {
    let action: String
    let sessionID: String
    let message: String
    var busyDelivery: String? = nil
    var author: String? = nil
    var attachments: [String] = []
    var turnOptions: MessageTurnOptions? = nil

    enum CodingKeys: String, CodingKey { case action; case sessionID = "sessionId"; case message; case busyDelivery; case author; case attachments; case serviceTier; case outputSchema }

    func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(action, forKey: .action)
        try container.encode(sessionID, forKey: .sessionID)
        try container.encode(message, forKey: .message)
        try container.encodeIfPresent(busyDelivery, forKey: .busyDelivery)
        try container.encodeIfPresent(author, forKey: .author)
        if !attachments.isEmpty { try container.encode(attachments, forKey: .attachments) }
        if let tier = turnOptions?.serviceTier, !tier.isEmpty { try container.encode(tier, forKey: .serviceTier) }
        try container.encodeIfPresent(turnOptions?.outputSchema, forKey: .outputSchema)
    }
}

private struct EmptyResponse: Decodable {}

private struct UploadResponse: Decodable {
    let upload: UploadedAttachment
}

// The row is already cancelled by the time this decodes, so an unreadable result falls back to the row itself.
private struct CancelQueuedResponse: Decodable {
    var result: CancelledQueueItem? = nil

    private enum CodingKeys: String, CodingKey { case result }

    init(from decoder: Decoder) throws {
        result = try? decoder.container(keyedBy: CodingKeys.self).decodeIfPresent(CancelledQueueItem.self, forKey: .result)
    }
}

private struct ProjectAddResponse: Decodable {
    let project: ProjectIdentity?
    let created: Bool?
}

private struct LeadResponse: Decodable {
    let coordinator: ProjectLead
}

struct ActionReceipt: Decodable {
    let result: DeliveryReceipt?
}

struct ChannelSendResult: Decodable {
    struct Recipient: Decodable, Equatable {
        var sessionId: String?
        var coordinator: String?
        let outcome: String
        var detail: String?
    }

    struct Host: Decodable, Equatable {
        var id: String? = nil
        let name: String
        let state: String
        var detail: String?
    }

    let recipients: [Recipient]
    var hosts: [Host]? = nil
    var unreachable: [String]? = nil
    var exceptHosts: [String]? = nil
}
struct DeliveryReceipt: Decodable {
    let deliveryId: Int64?
    var requestId: String? = nil
    var output: String? = nil
    let evidence: String?
    let status: String?
    let queueId: Int64?
    let detail: String?
    var waitingOn: WaitingState? = nil
    var movedTo: String? = nil
    var notice: String? = nil
    var deliveredAs: String? = nil

    var failure: String? {
        guard evidence == "failed" else { return nil }
        return DeliveryFailure.reason(detail)
    }
}

enum DeliveryFailure {
    static let label = "Delivery failed"

    static func reason(_ detail: String?) -> String {
        detail.flatMap { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.flatMap { $0.isEmpty ? nil : $0 } ?? label
    }

    static func sentence(_ detail: String?, then next: String) -> String {
        let reason = reason(detail)
        let ended = reason.last.map { ".!?".contains($0) } ?? false
        return reason + (ended ? " " : ". ") + next
    }
}
