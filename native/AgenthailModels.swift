import Combine
import Foundation
import ImageIO

enum TimestampParser {
    static func date(_ value: String) -> Date? {
        guard let date = (try? fractional.parse(value)) ?? (try? wholeSecond.parse(value)), date.timeIntervalSince1970 > 0 else { return nil }
        return date
    }

    private static let fractional = Date.ISO8601FormatStyle(includingFractionalSeconds: true)
    private static let wholeSecond = Date.ISO8601FormatStyle()
}

struct ClaudeCreationSettings {
    var name = ""
    var worktree = ""
    var agent = ""
    var effort = ""
    var permissionMode = ""
    var configRoot = ""
    var fields: [String: String] {
        ["name": name, "worktree": worktree, "agent": agent, "effort": effort, "permissionMode": permissionMode, "configRoot": configRoot].filter { !$0.value.isEmpty }
    }
}

struct CodexCreationSettings {
    var approvalPolicy = ""
    var serviceTier = ""
    var outputSchema: Any?

    var isEmpty: Bool { approvalPolicy.isEmpty && serviceTier.isEmpty && outputSchema == nil }

    var fields: [String: Any] {
        var fields: [String: Any] = [:]
        if !approvalPolicy.isEmpty { fields["approvalPolicy"] = approvalPolicy }
        if !serviceTier.isEmpty { fields["serviceTier"] = serviceTier }
        if let outputSchema { fields["outputSchema"] = outputSchema }
        return fields
    }
}

/// A Claude config directory and the login it holds now. Sending no config
/// root lets the host's policy choose one.
struct ClaudeConfigRootOption: Decodable, Hashable, Identifiable {
    struct Login: Decodable, Hashable {
        var email: String? = nil
    }
    let name: String
    let root: String
    let primary: Bool
    var signedInAs: Login? = nil
    var login: String? = nil
    var loginSource: String? = nil
    var proxy: String? = nil
    var usage: ProviderUsage? = nil
    var best: String? = nil
    var full: Bool? = nil
    var fullUntil: String? = nil
    var id: String { root }
    var signedIn: Bool { signedInAs != nil }
    var fullWithNoTime: Bool { proxy != nil && full == true && fullUntil == nil }
    var readsUsage: Bool { signedIn || proxy != nil }
    var selectable: Bool { signedIn || login == "api_key" || login == "proxy" }

    func exhaustedUntil(now: Date = Date()) -> Date? {
        if proxy != nil {
            guard full == true, let until = fullUntil.flatMap(TimestampParser.date), until > now else { return nil }
            return until
        }
        let resets = (usage?.limits ?? []).filter { $0.percent >= 100 }.compactMap { limit in
            limit.resetsAt.flatMap(TimestampParser.date)
        }.filter { $0 > now }
        return resets.max()
    }

}

struct SessionAdoptResult: Decodable, Hashable {
    var stopped: String? = nil
    var unchanged: Bool? = nil

    var summary: String {
        if unchanged == true { return "Already runs in Agenthail." }
        guard let stopped else { return "Opened in Agenthail." }
        return "Opened in Agenthail. Stopped the \(stopped) that held it."
    }
}

struct APIErrorEnvelope: Decodable {
    let code: String
    let message: String
}

struct SessionAdoptReply: Decodable {
    let ok: Bool?
    var result: SessionAdoptResult? = nil
    var error: APIErrorEnvelope? = nil
    var busy: String? = nil
    var question: String? = nil
}

enum SessionAdoptOutcome: Equatable {
    case adopted(SessionAdoptResult)
    case needsConsent(String)
    case busy(String)
}

/// Drives opening a terminal or background Claude session in Agenthail for
/// the Mac and iPhone sheets. Stopping a terminal process always waits for
/// the person to confirm it.
@MainActor
final class SessionAdoptController: ObservableObject {
    enum Phase: Equatable {
        case ready
        case adopting
        case confirmTerminal(String)
        case done(String)
        case failed(String)
    }

    @Published private(set) var phase: Phase = .ready
    let session: SessionState

    init(session: SessionState) {
        self.session = session
    }

    var canAdopt: Bool { phase == .ready && session.canAdopt }

    func adopt(api: AgenthailAPI, stopTerminal: Bool = false) async {
        guard session.canAdopt else { return }
        phase = .adopting
        do {
            switch try await api.adoptSession(id: session.id, stopTerminal: stopTerminal) {
            case .adopted(let result): phase = .done(result.summary)
            case .needsConsent(let message): phase = .confirmTerminal(message)
            case .busy(let reason): phase = .failed("The session is busy: \(reason). Open it in Agenthail when it is idle.")
            }
        } catch {
            phase = .failed(AgenthailAPIError.userMessage(error))
        }
    }

    func cancelConfirmation() { phase = .ready }
}

/// The config directory holding a Claude session's transcript, with the
/// login that directory holds now.
struct SessionConfigRoot: Codable, Hashable {
    let name: String
    let root: String
    var signedInAs: String? = nil

    var summary: String {
        guard let signedInAs, !signedInAs.isEmpty else { return name }
        return "\(name) · currently signed in as \(signedInAs)"
    }
}

/// One config root's current usage, read from claude.ai after the new-session
/// form has shown the roots.
/// An account's limits as its provider last reported them, at fetchedAt.
struct ProviderUsage: Decodable, Hashable {
    struct Limit: Decodable, Hashable {
        let kind: String
        let percent: Double
        var resetsAt: String? = nil
    }
    var fetchedAt: String? = nil
    var limits: [Limit]? = nil
}

struct ClaudeRootPick: Decodable, Hashable {
    let root: String
    let name: String
    var account: String? = nil
    let reason: String
}

struct ClaudeRootUsage: Decodable {
    let root: String
    var usage: ProviderUsage? = nil
    var usageProblem: String? = nil
    var best: String? = nil
    var full: Bool? = nil
    var fullUntil: String? = nil
}

struct UsageReport: Decodable, Hashable {
    struct Meter: Decodable, Hashable {
        let provider: String
        let kind: String
        let label: String
        var scope: String? = nil
        let percent: Double
        var severity: String? = nil
        var resetsAt: String? = nil
        let asOf: String
        let aged: Bool
        var until: String? = nil
        var ceiling: Double? = nil
    }
    struct Proxy: Decodable, Hashable {
        let name: String
        let id: String
        var url: String? = nil
    }
    struct ProxyAccount: Decodable, Hashable {
        let id: String
        let provider: String
        let label: String
        let status: String
        var nextRetry: String? = nil
        var preferred: Bool? = nil
        var routed: Bool? = nil
        var setOn: String? = nil
        var setAt: String? = nil
        var meters: [Meter]? = nil
        var asOf: String? = nil
    }
    struct Routing: Decodable, Hashable {
        var account: String? = nil
        var full: Bool? = nil
        var freesAt: String? = nil
    }
    struct Set: Decodable, Hashable {
        let host: String
        let hostId: String
        var local: Bool? = nil
        var provider: String? = nil
        var name: String? = nil
        var account: String? = nil
        var login: String? = nil
        var loginSource: String? = nil
        var root: String? = nil
        var primary: Bool? = nil
        var meters: [Meter]? = nil
        var asOf: String? = nil
        var problem: String? = nil
        var problemDetail: String? = nil
        var proxy: Proxy? = nil
        var accounts: [ProxyAccount]? = nil
        var proxyProblem: String? = nil
        var routing: Routing? = nil
    }
    var sets: [Set]? = nil
}

struct SessionCreationOptions: Decodable {
    struct Surface: Decodable, Identifiable {
        static let builtIn = ["claude", "codex", "notion"]
        let id: String
        let workspace: Bool
        var connected: Bool? = nil
        var label: String? = nil
        var modes: [String]? = nil
        var name: String { label ?? id.capitalized }
        var isACP: Bool { !Self.builtIn.contains(id) }
    }
    var host: SessionHost? = nil
    let surfaces: [Surface]
    let projects: [LaunchProject]
    var launchers: [LauncherOption]? = nil
    var claudeConfigRoots: [ClaudeConfigRootOption]? = nil
    var folders: [String]? = nil
    var claudePick: ClaudeRootPick? = nil
}

/// A project a new session can start in, most recently active first. The
/// root path is where the session starts.
struct LaunchProject: Decodable, Hashable, Identifiable {
    let id: String
    let displayName: String
    let rootPath: String
    let kind: String
    var added: Bool? = nil
}

struct CreationHost: Hashable, Identifiable {
    let id: String
    let name: String
    let state: String
    var isLocal: Bool { id.isEmpty }
    var isAvailable: Bool { state == "connected" }
    var stateLabel: String { HostHealth(id: id, name: name, state: state).stateLabel }
}

/// Where a new session starts and the launch catalog read from that host.
/// An empty host id is this machine. Loads carry the generation they were
/// started for, so an answer for a host the user already left is dropped.
struct CreationHostPicker {
    private(set) var hosts: [CreationHost] = []
    private(set) var selected = ""
    private(set) var options: SessionCreationOptions?
    private(set) var models: [String: [ModelOption]] = [:]
    private(set) var loadError: String?
    private(set) var generation = 0

    init(daemon: DaemonState?, selectedSession: SessionState?) {
        update(daemon: daemon)
        if let host = selectedSession?.host, host.state != "local", hosts.contains(where: { $0.id == host.id && $0.isAvailable }) {
            selected = host.id
        }
    }

    var isVisible: Bool { hosts.count > 1 }
    var selectedHost: CreationHost? { hosts.first { $0.id == selected } }
    var hostQuery: String? { selected.isEmpty ? nil : selected }
    var isLoading: Bool { options == nil && loadError == nil }
    var canStart: Bool { options != nil && (selected.isEmpty || selectedHost?.isAvailable == true) }
    var projects: [LaunchProject] { options?.projects ?? [] }
    var claudeConfigRoots: [ClaudeConfigRootOption] { options?.claudeConfigRoots ?? [] }
    var claudePick: ClaudeRootPick? { options?.claudePick }

    init(hosts: [CreationHost], selectedSession: SessionState?) {
        update(hosts: hosts)
        if let id = selectedSession?.host?.id, self.hosts.contains(where: { $0.id == id && $0.isAvailable }) {
            selected = id
        }
    }

    mutating func update(daemon: DaemonState?) {
        let paired = daemon?.hosts ?? []
        if let local = daemon?.host, !paired.isEmpty {
            update(hosts: [CreationHost(id: "", name: local.name, state: "connected")] + paired.map { CreationHost(id: $0.id, name: $0.name, state: $0.state) })
        } else {
            update(hosts: [])
        }
    }

    mutating func update(hosts next: [CreationHost]) {
        hosts = next
        guard selectedHost == nil else { return }
        let fallback = hosts.first { $0.isLocal || $0.isAvailable }?.id ?? ""
        guard !(selected.isEmpty && fallback.isEmpty) else { return }
        selected = fallback
        options = nil
        models = [:]
        loadError = nil
        generation += 1
    }

    @discardableResult
    mutating func select(_ id: String) -> Bool {
        guard id != selected, hosts.contains(where: { $0.id == id && $0.isAvailable }) else { return false }
        selected = id
        options = nil
        models = [:]
        loadError = nil
        generation += 1
        return true
    }

    func owns(_ session: SessionState?) -> Bool {
        guard let session else { return false }
        return (session.remoteHostName == nil ? "" : session.host?.id ?? "") == selected
    }

    /// Where a new session starts by default: the selected session's checkout
    /// when it is on the chosen host, else that host's most recent project.
    func defaultFolder(selected session: SessionState?) -> String {
        (owns(session) ? session.flatMap { $0.checkout?.path ?? $0.cwd } : nil) ?? projects.first?.rootPath ?? ""
    }

    mutating func receive(options next: SessionCreationOptions, for loaded: Int) {
        guard loaded == generation else { return }
        options = next
        loadError = nil
    }

    mutating func receive(usage next: ClaudeRootUsage, for loaded: Int) {
        guard loaded == generation, let index = options?.claudeConfigRoots?.firstIndex(where: { $0.root == next.root }) else { return }
        options?.claudeConfigRoots?[index].usage = next.usage
        options?.claudeConfigRoots?[index].best = next.best
        options?.claudeConfigRoots?[index].full = next.full
        options?.claudeConfigRoots?[index].fullUntil = next.fullUntil
    }

    mutating func receive(pick next: ClaudeRootPick, for loaded: Int) {
        guard loaded == generation else { return }
        options?.claudePick = next
    }

    mutating func receive(models next: [ModelOption], agent: String, for loaded: Int) {
        guard loaded == generation else { return }
        models[agent] = next
    }

    mutating func fail(_ message: String, for loaded: Int) {
        guard loaded == generation else { return }
        loadError = message
    }
}
struct CreationModels: Decodable { let models: [ModelOption] }
struct QueuePage: Decodable {
    var items: [QueueState]
}
struct SessionCreationReceipt: Decodable {
    let ok: Bool?
    let status: String?
    let accepted: Bool?
    let warning: String?
    let session: RawSession?
    let sessionId: String?
    let error: APIErrorEnvelope?
    let launcher: String?
    let location: SessionRuntime.Location?
    var sent: Bool? = nil
    var detail: String? = nil
    var id: String? { session?.id ?? sessionId }
    var firstMessageNotSent: Bool { sent == false }
    static let notSentMessage = "The session started, but it was interrupted before your first message reached it. Your message is back in the composer."
    static let notSentUnopenedMessage = "The session started, but it was interrupted before your first message reached it, and it isn't in the sidebar yet. Your message is still here, and it is waiting in that session's composer for when the session appears."
    var outcomeUnknown: Bool { ["create_unknown", "host_outcome_unknown", "action_outcome_unknown"].contains(error?.code) }
    static let unknownOutcomeMessage = "Agenthail can't tell whether this session started. Check the sidebar before trying again."
}

struct APIVersion: Decodable {
    let protocolVersion: Int
    let minimumProtocol: Int
    let maximumProtocol: Int
    let pushRelayUrl: String?
    var version: String? = nil
    var revision: String? = nil
    var modified: Bool? = nil

    enum CodingKeys: String, CodingKey {
        case protocolVersion = "protocol"
        case minimumProtocol
        case maximumProtocol
        case pushRelayUrl
        case version
        case revision
        case modified
    }

    /// The build the daemon runs; nil for a daemon too old to say.
    var build: AgenthailBuild? {
        version.map { AgenthailBuild(version: $0, revision: revision ?? "unknown", modified: modified ?? false) }
    }
}

/// The build an Agenthail daemon or app came from.
struct AgenthailBuild: Codable, Hashable {
    let version: String
    let revision: String
    var modified = false

    /// v0.2.68 (e387b0d8), as doctor names a build.
    var label: String {
        "\(version) (\(revision.prefix(8))\(modified ? ", modified" : ""))"
    }

    var revisionKnown: Bool { !revision.isEmpty && revision != "unknown" }

    /// The build this app was packaged from, or nil when it was built without
    /// naming its commit.
    static func app(_ info: [String: Any]?) -> AgenthailBuild? {
        guard let revision = info?["AgenthailRevision"] as? String, !revision.isEmpty else { return nil }
        let version = info?["CFBundleShortVersionString"] as? String ?? "unknown"
        return AgenthailBuild(version: version, revision: revision, modified: info?["AgenthailRevisionModified"] as? Bool ?? false)
    }

    /// What to tell the person when the daemon this app runs with is another
    /// build. Builds that do not both name an unmodified commit are not compared.
    static func daemonNotice(app: AgenthailBuild?, daemon: AgenthailBuild?) -> String? {
        guard let app, let daemon, app.revisionKnown, daemon.revisionKnown, !app.modified, !daemon.modified,
              app.revision != daemon.revision else { return nil }
        return "The running daemon is \(daemon.label); this app is \(app.label). Restart Agenthail to use this version."
    }
}

struct Capabilities: Codable, Hashable {
    var send = false
    var stream = false
    var reply = false
    var goal = false
    var goalSet = false
    var compact = false
    var model = false
    var interrupt = false
    var steer = false
    /// Missing on an older computer, whose steer takes no attachments at all.
    var steerImages: Bool? = nil
    var attach = false
    var commands = false
    var respond = false
    var permissionMode = false
    var personMessage = "turn"
    var remoteControl = false
    var lifecycle = SessionLifecycle()

    init(send: Bool = false, stream: Bool = false, reply: Bool = false, goal: Bool = false, goalSet: Bool = false, compact: Bool = false, model: Bool = false, interrupt: Bool = false, steer: Bool = false, attach: Bool = false, commands: Bool = false, respond: Bool = false, permissionMode: Bool = false, personMessage: String = "turn", remoteControl: Bool = false, lifecycle: SessionLifecycle = SessionLifecycle()) {
        (self.send, self.stream, self.reply, self.goal, self.goalSet, self.compact, self.model, self.interrupt, self.steer, self.attach, self.commands, self.respond, self.permissionMode, self.personMessage, self.remoteControl, self.lifecycle) = (send, stream, reply, goal, goalSet, compact, model, interrupt, steer, attach, commands, respond, permissionMode, personMessage, remoteControl, lifecycle)
    }

    var reachesAsNote: Bool { personMessage == "note" }

    // A paired host on an older release omits goalSet, attach, commands,
    // respond, permissionMode, personMessage, remoteControl and lifecycle; it
    // cannot do any of them, and its messages are taken as the person's turn.
    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        send = try container.decode(Bool.self, forKey: .send)
        stream = try container.decode(Bool.self, forKey: .stream)
        reply = try container.decode(Bool.self, forKey: .reply)
        goal = try container.decode(Bool.self, forKey: .goal)
        goalSet = try container.decodeIfPresent(Bool.self, forKey: .goalSet) ?? false
        compact = try container.decode(Bool.self, forKey: .compact)
        model = try container.decode(Bool.self, forKey: .model)
        interrupt = try container.decode(Bool.self, forKey: .interrupt)
        steer = try container.decode(Bool.self, forKey: .steer)
        steerImages = try container.decodeIfPresent(Bool.self, forKey: .steerImages)
        attach = try container.decodeIfPresent(Bool.self, forKey: .attach) ?? false
        commands = try container.decodeIfPresent(Bool.self, forKey: .commands) ?? false
        respond = try container.decodeIfPresent(Bool.self, forKey: .respond) ?? false
        permissionMode = try container.decodeIfPresent(Bool.self, forKey: .permissionMode) ?? false
        personMessage = try container.decodeIfPresent(String.self, forKey: .personMessage) ?? "turn"
        remoteControl = try container.decodeIfPresent(Bool.self, forKey: .remoteControl) ?? false
        lifecycle = try container.decodeIfPresent(SessionLifecycle.self, forKey: .lifecycle) ?? SessionLifecycle()
    }
}

/// The operations on a session's process that its runtime supports.
struct SessionLifecycle: Codable, Hashable {
    var status = false
    var logs = false
    var stop = false
    var resume = false
    /// The session can be reopened in Agenthail's host.
    var adopt = false

    init(status: Bool = false, logs: Bool = false, stop: Bool = false, resume: Bool = false, adopt: Bool = false) {
        (self.status, self.logs, self.stop, self.resume, self.adopt) = (status, logs, stop, resume, adopt)
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        status = try container.decodeIfPresent(Bool.self, forKey: .status) ?? false
        logs = try container.decodeIfPresent(Bool.self, forKey: .logs) ?? false
        stop = try container.decodeIfPresent(Bool.self, forKey: .stop) ?? false
        resume = try container.decodeIfPresent(Bool.self, forKey: .resume) ?? false
        adopt = try container.decodeIfPresent(Bool.self, forKey: .adopt) ?? false
    }

    /// Any operation on the session's own process. Adoption is offered on its
    /// own, not in the process operations.
    var any: Bool { status || logs || stop || resume }
}

struct SurfaceState: Decodable, Identifiable, Equatable {
    var id: String { name }
    let name: String
    let connected: Bool
    let error: String?
    let health: String
    let healthDetail: String?
    let capabilities: Capabilities
    var runtime: SurfaceRuntime? = nil
    var repairAction: String? = nil
    var repairLabel: String? = nil

    /// Browser sign-in or the agent turned off, a computer with no browser, or
    /// an agent not installed here: states the surface reports, not problems
    /// to act on.
    var isStatedLimit: Bool { ["signin_off", "signin_unavailable", "agent_off", "agent_unavailable"].contains(health) }
    var needsAttention: Bool { (health != "healthy" && !isStatedLimit) || !(runtime?.advice.isEmpty ?? true) }
}

struct SurfaceRuntimeNote: Decodable, Equatable {
    let problem: String
    let message: String
    let remediation: String?
}

struct SurfaceRuntime: Decodable, Equatable {
    let name: String
    let reachable: Bool
    let durable: Bool
    let problem: String?
    let detail: String?
    let remediation: String?
    let notes: [SurfaceRuntimeNote]?

    var advice: [String] {
        var lines: [String] = []
        if problem != nil {
            lines.append([detail, remediation.map { "Fix: \($0)" }].compactMap { $0 }.joined(separator: ". "))
        }
        for note in notes ?? [] {
            lines.append(note.remediation.map { "\(note.message). Fix: \($0)" } ?? note.message)
        }
        return lines
    }
}

struct SessionState: Codable, Identifiable, Hashable {
    var id: String
    let surface: String
    let name: String
    let alias: String?
    var status: String
    let lastActive: String?
    var queueCount: Int
    let open: Bool
    var current: Bool
    var currentReason: String?
    var archived: Bool? = nil
    let capabilities: Capabilities
    let readOnly: Bool?
    let readOnlyReason: String?
    var cwd: String? = nil
    var project: ProjectIdentity? = nil
    var checkout: CheckoutIdentity? = nil
    var runtime: SessionRuntime? = nil
    var subagent: SubagentIdentity? = nil
    var subagents: SubagentRollup? = nil
    var hiddenSubagents: SubagentRollup? = nil
    var listed: Bool? = nil
    var host: SessionHost? = nil
    var unavailableReason: String? = nil
    var transport: String? = nil
    var waitingOn: WaitingState? = nil
    var backgroundTasks: BackgroundTasks? = nil
    var usageLimit: UsageLimitState? = nil
    var turnStop: TurnStopState? = nil
    var limitResume: LimitResumeState? = nil
    var activity: SessionActivity? = nil
    var plan: SessionPlan? = nil
    var holders: [SessionHolder]? = nil
    var replacedLead: [CoordinatorTenure]? = nil
    var attention: RowAttention? = nil
    var claudeConfigRoot: SessionConfigRoot? = nil
    var runtimeKind: String? = nil
    var placement: String? = nil
    var registeredAt: String? = nil
    var endTurn: SessionEndTurn? = nil
    var turnState: SessionTurnState? = nil
    var ask: SessionAsk? = nil
    var move: SessionMove? = nil
    var worktree: WorkState? = nil
    var pinnedAt: String? = nil
    var heldWork: [HeldWork]? = nil
    var display: SessionDisplay? = nil
    var heldByName: String? = nil
    var isPinned: Bool { pinnedAt != nil }
    var composerTurnNotice: String { PersonMessageNote.text(capabilities, canAdopt: canAdopt) }
    /// A session its daemon can open in Agenthail's host.
    var canAdopt: Bool { capabilities.lifecycle.adopt && !isReadOnly }

    var displayName: String {
        if let alias, !alias.isEmpty { return "@\(alias)" }
        return name.isEmpty ? id : SessionNames.display(name)
    }

    var isWorking: Bool { status == "busy" }
    func workingLabel(now: Date) -> String { activity?.workingLabel(now: now) ?? "Working" }
    var isWaitingOnYou: Bool { waitingOn != nil }
    /// The task list's progress while the session is open and has steps
    /// left. The row keeps the plan after the session closes; a session that
    /// stopped part way shows no badge.
    var livePlan: SessionPlan? {
        guard open, status != "offline", !isUnavailable, let plan, plan.total > 0, plan.done < plan.total else { return nil }
        return plan
    }
    var waitingPlace: WaitingPlace? {
        waitingOn.map { WaitingPlace($0, runtimeKind: runtimeKind, lifecycle: isReadOnly ? SessionLifecycle() : capabilities.lifecycle) }
    }
    /// Between turns with background tasks still running: not finished yet.
    var isWaitingOnBackground: Bool { !isWorking && backgroundTasks?.running == true }
    /// What a usage limit did to the session: when it resumes, or that it stays stopped.
    var limitLabel: String? { limitResume?.label ?? usageLimit?.label }
    var isReadOnly: Bool { readOnly == true }
    var remoteHostName: String? {
        guard let host, host.state != "local" else { return nil }
        return host.name
    }
    /// The remote host's name without a DNS domain, for a one-line badge.
    var shortRemoteHostName: String? {
        remoteHostName.map { name in String(name.split(separator: ".", maxSplits: 1).first ?? Substring(name)) }
    }
    var isUnavailable: Bool { remoteHostName != nil && !(unavailableReason ?? "").isEmpty }
    var unreachableHostName: String? {
        guard let host, host.state != "local", host.state != "connected" || isUnavailable else { return nil }
        return shortRemoteHostName ?? host.name
    }
    /// The paired host that owns this session, or nil for this machine.
    var remoteHostID: String? { remoteHostName == nil ? nil : host?.id }
    var modelCatalogKey: String { "\(remoteHostID ?? "")/\(surface)" }
    var canCallByVoice: Bool { remoteHostID == nil }
}

struct SessionHost: Codable, Hashable {
    let id: String
    let name: String
    let state: String
}

struct HostHealth: Decodable, Hashable, Identifiable {
    let id: String
    let name: String
    let state: String
    var detail: String? = nil
    var notice: String? = nil
    var build: AgenthailBuild? = nil

    var stateLabel: String {
        switch state {
        case "connected": return "Connected"
        case "connecting": return "Connecting"
        case "unreachable": return "Unreachable"
        case "unauthorized": return "Pairing revoked"
        case "incompatible": return "Needs update"
        default: return state.capitalized
        }
    }
    var isHealthy: Bool { state == "connected" }
}

/// What a session runs in the background. Ambient tasks, such as file
/// watchers, are listed but do not keep it running.
struct BackgroundTasks: Codable, Hashable {
    let running: Bool
    var tasks: [BackgroundTask]? = nil
    var since: String? = nil
    let source: String

    var activeCount: Int { (tasks ?? []).filter { $0.ambient != true }.count }
    var summary: String {
        if !running { return "Only ambient tasks run" }
        let count = activeCount
        return count == 0 ? "Background work running" : "\(count) background task\(count == 1 ? "" : "s") running"
    }
    /// Where the list came from, when it is not Claude's own report.
    var sourceNote: String? {
        switch source {
        case "status": return "Claude reports a background shell but not which one."
        default: return nil
        }
    }
}

struct BackgroundTask: Codable, Hashable, Identifiable {
    let id: String
    let kind: String
    var description: String? = nil
    var parentId: String? = nil
    var ambient: Bool? = nil
    var since: String? = nil

    var kindLabel: String {
        switch kind {
        case "shell": return "Shell"
        case "agent": return "Agent"
        case "monitor": return "Monitor"
        default: return kind.capitalized
        }
    }
    var line: String {
        let text = description.flatMap { $0.isEmpty ? nil : $0 } ?? id
        return ambient == true ? "\(kindLabel): \(text) (ambient)" : "\(kindLabel): \(text)"
    }
}

/// A question, plan or approval the session is waiting on its user to answer.
/// An answerable one is held by Agenthail and answered here.
struct WaitingState: Codable, Hashable {
    let kind: String
    let id: String
    var since: String? = nil
    var answerable: Bool? = nil
}

/// Where a session's wait is answered: here, in its terminal, or wherever
/// else it runs. A hosted or background session's prompt that Agenthail does
/// not hold has nowhere to answer it; stopping and resuming the session
/// clears it.
enum WaitingPlace: Equatable {
    case agenthail, dialog, terminal, restart, elsewhere

    init(_ waiting: WaitingState, runtimeKind: String?, lifecycle: SessionLifecycle) {
        if waiting.answerable == true {
            self = .agenthail
        } else if waiting.kind == "dialog" {
            self = .dialog
        } else if lifecycle.stop && lifecycle.resume {
            self = .restart
        } else if runtimeKind == "claude-cli" {
            self = .terminal
        } else {
            self = .elsewhere
        }
    }

    /// The session's status while it waits here.
    var label: String {
        switch self {
        case .agenthail, .elsewhere: return "Waiting on you"
        case .dialog: return "Dialog open in its terminal"
        case .terminal: return "Waiting in its terminal"
        case .restart: return "Prompt out of reach"
        }
    }
}

struct SessionDisplay: Codable, Hashable {
    let kind: String
    let label: String
    var detail: String? = nil
    var waitingPlace: String? = nil
    var resetsAt: String? = nil
}

/// A session whose last turn a usage limit refused, and when it lifts.
struct UsageLimitState: Codable, Hashable {
    var resetsAt: String? = nil

    var label: String {
        guard let resetsAt, let date = TimestampParser.date(resetsAt) else { return "Usage limit reached" }
        return "Usage limit, resets \(date.formatted(date: .omitted, time: .shortened))"
    }
}

/// A session whose last turn a refusal or an API error ended. A refused
/// conversation refuses every later turn.
struct TurnStopState: Codable, Hashable {
    var turnId: String
    var at: String? = nil
    var reason: String
    var refused: Bool? = nil

    var detail: String { refused == true ? "Safeguards refused this conversation; start a new one" : reason }
}

/// A session a usage limit stopped, as its computer resumes it: waiting for
/// the reset, or kept stopped (canceled, or its reset passed long ago).
struct LimitResumeState: Codable, Hashable {
    struct MoveOffer: Codable, Hashable {
        let root: String
        var account: String? = nil
        var reason: String? = nil

        var name: String { account ?? root }
    }

    var state: String
    var refusedAt: String? = nil
    var resetsAt: String? = nil
    var moveTo: MoveOffer? = nil
    var note: String? = nil

    var isWaiting: Bool { state == "waiting" }

    var label: String {
        if let note = note?.trimmingCharacters(in: .whitespacesAndNewlines), !note.isEmpty { return note }
        guard isWaiting else { return "Stopped by usage limit" }
        guard let resetsAt, let date = TimestampParser.date(resetsAt) else { return "Usage limit, resumes when it lifts" }
        let time = Calendar.current.isDateInToday(date) ? date.formatted(date: .omitted, time: .shortened) : date.formatted(.dateTime.weekday(.abbreviated).hour().minute())
        return "Usage limit, resumes \(time)"
    }
}

/// How a working session's turn is going, as its daemon reads it. It never
/// changes the session's status; it only lets a quiet turn say how long it
/// has been quiet and what it is running.
struct SessionActivity: Codable, Hashable {
    struct RunningTool: Codable, Hashable {
        let name: String
        var startedAt: String? = nil
    }

    var busySince: String? = nil
    var lastProgressAt: String? = nil
    var tool: RunningTool? = nil
    var noProcess: Bool? = nil
    var finishingSince: String? = nil

    func workingLabel(now: Date) -> String {
        finishingLabel(now: now) ?? quietNote(now: now).map { "Working · " + $0 } ?? "Working"
    }

    func note(now: Date) -> String? { finishingLabel(now: now) ?? quietNote(now: now) }

    private func finishingLabel(now: Date) -> String? {
        guard let raw = finishingSince, let since = SessionTree.parseTimestamp(raw) else { return nil }
        let elapsed = now.timeIntervalSince(since)
        return elapsed >= 60 ? "Finishing · running hooks · " + Self.duration(elapsed) : "Finishing · running hooks"
    }

    /// How long a working turn stays quiet before its row says so.
    static let quietAfter: TimeInterval = 10 * 60

    /// "idle 12m · Bash" once the turn has
    /// been quiet for quietAfter, or nil before.
    func quietNote(now: Date) -> String? {
        guard let raw = lastProgressAt ?? busySince, let last = SessionTree.parseTimestamp(raw) else { return nil }
        let quiet = now.timeIntervalSince(last)
        guard quiet >= Self.quietAfter else { return nil }
        var parts = ["idle " + Self.shortDuration(quiet)]
        if noProcess == true {
            parts.append("no Claude process")
        } else if let tool {
            parts.append(tool.name)
        }
        return parts.joined(separator: " · ")
    }

    static func shortDuration(_ interval: TimeInterval) -> String {
        let minutes = Int(interval / 60)
        return minutes >= 60 ? "\(minutes / 60)h" : "\(minutes)m"
    }

    static func duration(_ interval: TimeInterval) -> String {
        let minutes = Int(interval / 60)
        guard minutes >= 60 else { return "\(minutes) min" }
        return minutes % 60 == 0 ? "\(minutes / 60) hr" : "\(minutes / 60) hr \(minutes % 60) min"
    }
}

/// How far a session is through the task list its agent keeps, as its
/// daemon reads it. current is the step in progress, when one is.
struct SessionPlan: Codable, Hashable {
    let done: Int
    let total: Int
    var current: String? = nil

    var badge: String { "\(done)/\(total)" }
    var spokenLabel: String { "\(done) of \(total) tasks done" }
    var detail: String { current.map { spokenLabel + " · " + $0 } ?? spokenLabel }
}

struct SubagentIdentity: Codable, Hashable {
    let parentId: String
    let rootId: String
    let depth: Int
    var nickname: String? = nil
    var role: String? = nil
}

struct SubagentRollup: Codable, Hashable {
    let count: Int
    let working: Int
}

struct SessionFamily: Identifiable, Equatable {
    struct Member: Identifiable, Equatable {
        let id: String
        let depth: Int
        let isWorker: Bool
        let isTask: Bool
        private let cell: SessionCell

        var session: SessionState { cell.state }

        init(session: SessionState, depth: Int, isWorker: Bool = false, isTask: Bool = false) { self.init(cell: SessionCell(session), depth: depth, isWorker: isWorker, isTask: isTask) }

        init(cell: SessionCell, depth: Int, isWorker: Bool = false, isTask: Bool = false) {
            id = cell.state.id
            self.depth = depth
            self.isWorker = isWorker
            self.isTask = isTask
            self.cell = cell
        }

        static func == (lhs: Self, rhs: Self) -> Bool {
            lhs.id == rhs.id && lhs.depth == rhs.depth && lhs.isWorker == rhs.isWorker && lhs.isTask == rhs.isTask && lhs.cell === rhs.cell
        }
    }

    let id: String
    let members: [Member]
    let workingSubagents: Int
    let workers: WorkerRollup?
    let tasks: WorkerRollup?
    // A task run takes the members nested under it.
    let crew: [Member]
    let taskRuns: [Member]
    private let rootCell: SessionCell

    var root: SessionState { rootCell.state }
    var isWorking: Bool { root.isWorking || workingSubagents > 0 }
    var isCurrent: Bool { isWorking || sessions.contains(where: \.current) }
    var sessions: [SessionState] { [root] + members.map(\.session) }
    var startsExpanded: Bool { (workers?.working ?? 0) + (workers?.needsYou ?? 0) > 0 }

    var tasksID: String { id + "#tasks" }

    init(root: SessionState, members: [Member], workingSubagents: Int, workers: WorkerRollup? = nil, tasks: WorkerRollup? = nil) {
        self.init(root: SessionCell(root), members: members, workingSubagents: workingSubagents, workers: workers, tasks: tasks)
    }

    init(root: SessionCell, members: [Member], workingSubagents: Int, workers: WorkerRollup? = nil, tasks: WorkerRollup? = nil) {
        id = root.state.id
        rootCell = root
        self.members = members
        self.workingSubagents = workingSubagents
        self.workers = workers
        self.tasks = tasks
        var crew: [Member] = [], taskRuns: [Member] = []
        var runDepth: Int?
        for member in members {
            if let depth = runDepth, member.depth <= depth { runDepth = nil }
            if runDepth == nil && member.isTask { runDepth = member.depth }
            if runDepth == nil { crew.append(member) } else { taskRuns.append(member) }
        }
        self.crew = crew
        self.taskRuns = taskRuns
    }

    func contains(_ sessionID: String?) -> Bool {
        guard let sessionID else { return false }
        return id == sessionID || members.contains { $0.id == sessionID }
    }

    func isExpanded(chosen: [String: Bool], selectedID: String?) -> Bool {
        guard !members.isEmpty else { return false }
        if members.contains(where: { $0.id == selectedID }) { return true }
        return chosen[id] ?? startsExpanded
    }

    func tasksExpanded(chosen: [String: Bool], selectedID: String?) -> Bool {
        guard !taskRuns.isEmpty else { return false }
        if taskRuns.contains(where: { $0.id == selectedID }) { return true }
        return chosen[tasksID] ?? false
    }

    func shownMembers(chosen: [String: Bool], selectedID: String?) -> [Member] {
        guard isExpanded(chosen: chosen, selectedID: selectedID) else { return [] }
        return crew + (tasksExpanded(chosen: chosen, selectedID: selectedID) ? taskRuns : [])
    }

    static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.id == rhs.id && lhs.rootCell === rhs.rootCell && lhs.workingSubagents == rhs.workingSubagents && lhs.workers == rhs.workers && lhs.tasks == rhs.tasks && lhs.members == rhs.members
    }
}

/// Refetches a session's subagents when it changes, its subagent counts do,
/// or the catalog reports a change among its hidden subagents.
struct SubagentFetchKey: Hashable {
    let sessionID: String
    let subagents: SubagentRollup?
    let hidden: SubagentRollup?
    let revision: Int

    init(_ session: SessionState, revision: Int) {
        sessionID = session.id
        subagents = session.subagents
        hidden = session.hiddenSubagents
        self.revision = revision
    }
}

/// The fetched subagent pages of the few sessions most recently shown; a
/// parent's page can run to hundreds of kilobytes.
struct SubagentPageCache {
    static let capacity = 4
    private(set) var errors: [String: String] = [:]
    private var rows: [String: [SessionState]] = [:]
    private var order: [String] = []
    private var revisions: [String: Int] = [:]

    func children(of parentID: String) -> [SessionState] { rows[parentID] ?? [] }
    func revision(_ parentID: String) -> Int { revisions[parentID] ?? 0 }
    func loading(_ parent: SessionState) -> Bool { (parent.hiddenSubagents?.count ?? 0) > 0 && rows[parent.id] == nil && errors[parent.id] == nil }
    func session(_ id: String) -> SessionState? { rows.values.lazy.flatMap { $0 }.first { $0.id == id } }

    mutating func store(_ sessions: [SessionState], for parentID: String) {
        rows[parentID] = sessions
        errors[parentID] = nil
        touch(parentID)
    }

    mutating func fail(_ message: String, for parentID: String) {
        errors[parentID] = message
        touch(parentID)
    }

    func holds(_ parentID: String) -> Bool { rows[parentID] != nil || errors[parentID] != nil }

    mutating func refetch(_ parentID: String) {
        rows[parentID] = nil
        errors[parentID] = nil
        revisions[parentID, default: 0] += 1
    }

    mutating func drop(_ parentID: String) {
        rows[parentID] = nil
        errors[parentID] = nil
        revisions[parentID] = nil
        order.removeAll { $0 == parentID }
    }

    /// A device's catalog stream reports a hidden subagent's arrival or change
    /// only as an unlisted removal without its parent, so an unknown one
    /// refetches every cached page.
    mutating func sessionRemoved(_ id: String, unlisted: Bool) {
        drop(id)
        let parents = rows.filter { $0.value.contains { $0.id == id } }.map(\.key)
        for parent in parents { rows[parent]?.removeAll { $0.id == id } }
        for parent in parents.isEmpty && unlisted ? Array(rows.keys) : parents {
            revisions[parent, default: 0] += 1
        }
    }

    private mutating func touch(_ parentID: String) {
        order.removeAll { $0 == parentID }
        order.append(parentID)
        while order.count > Self.capacity {
            let evicted = order.removeFirst()
            rows[evicted] = nil
            errors[evicted] = nil
            revisions[evicted] = nil
        }
    }
}

enum SessionFamilies {
    static func build(_ sessions: [SessionState]) -> [SessionFamily] {
        let ids = Set(sessions.map(\.id))
        var children: [String: [SessionState]] = [:]
        var roots: [SessionState] = []
        for session in sessions {
            if let parent = session.subagent?.parentId, parent != session.id, ids.contains(parent) {
                children[parent, default: []].append(session)
            } else {
                roots.append(session)
            }
        }
        var placed: Set<String> = []
        return roots.map { root in
            placed.insert(root.id)
            var members: [SessionFamily.Member] = []
            func walk(_ parentID: String, depth: Int) {
                for child in children[parentID] ?? [] where !placed.contains(child.id) {
                    placed.insert(child.id)
                    members.append(SessionFamily.Member(session: child, depth: depth))
                    walk(child.id, depth: depth + 1)
                }
            }
            walk(root.id, depth: 1)
            let observed = root.subagents ?? SubagentRollup(count: 0, working: 0)
            let counted = members.filter { $0.session.listed != false }
            return SessionFamily(
                root: root,
                members: members,
                workingSubagents: counted.filter { $0.session.isWorking }.count + observed.working
            )
        }
    }

    /// The direct subagents of a session: the fetched page, with any row the
    /// live session list holds taking the place of its fetched copy.
    static func children(of parentID: String, listed: [SessionState], fetched: [SessionState]) -> [SessionState] {
        let live = listed.filter { $0.subagent?.parentId == parentID }
        let liveIDs = Set(live.map(\.id))
        return fetched.filter { $0.subagent?.parentId == parentID && !liveIDs.contains($0.id) } + live
    }

    static func subagentSummary(_ family: SessionFamily) -> String {
        "\(family.workingSubagents) \(family.workingSubagents == 1 ? "subagent" : "subagents") working"
    }

    static func workerSummary(_ workers: WorkerRollup) -> String {
        var parts = ["\(workers.count) \(workers.count == 1 ? "worker" : "workers")"]
        if workers.working > 0 { parts.append("\(workers.working) working") }
        if workers.needsYou > 0 { parts.append("\(workers.needsYou) \(workers.needsYou == 1 ? "needs" : "need") you") }
        return parts.joined(separator: ", ")
    }

    static func taskSummary(_ tasks: WorkerRollup) -> String {
        var parts = ["\(tasks.count) \(tasks.count == 1 ? "one-off run" : "one-off runs")"]
        if tasks.working > 0 { parts.append("\(tasks.working) running") }
        if tasks.needsYou > 0 { parts.append("\(tasks.needsYou) \(tasks.needsYou == 1 ? "needs" : "need") you") }
        return parts.joined(separator: ", ")
    }

    static func tasksToggle(_ family: SessionFamily, expanded: Bool) -> String {
        let count = family.taskRuns.filter(\.isTask).count
        guard !expanded else { return count == 1 ? "Hide one-off run" : "Hide one-off runs" }
        return "Show " + taskSummary(family.tasks ?? WorkerRollup(count: count, working: 0, needsYou: 0))
    }

    static func membersNoun(_ family: SessionFamily) -> String {
        let kinds = [
            ("workers", family.members.contains(where: \.isWorker)),
            ("one-off runs", family.members.contains(where: \.isTask)),
            ("subagents", family.members.contains { !$0.isWorker && !$0.isTask }),
        ].filter(\.1).map(\.0)
        guard let last = kinds.last else { return "subagents" }
        return kinds.count == 1 ? last : kinds.dropLast().joined(separator: ", ") + " and " + last
    }

    static func membersCount(_ family: SessionFamily) -> String {
        let noun = membersNoun(family)
        guard family.members.count == 1 else { return "\(family.members.count) \(noun)" }
        return "1 \(noun.dropLast())"
    }

    static func label(_ session: SessionState) -> String {
        guard let nickname = session.subagent?.nickname, !nickname.isEmpty else { return session.title }
        if let role = session.subagent?.role, !role.isEmpty { return "\(nickname) (\(role))" }
        return nickname
    }

    static func title(_ session: SessionState, in sessions: [SessionState]) -> String {
        title(session) { id in sessions.first { $0.id == id } }
    }

    static func title(_ session: SessionState, lookup: (String) -> SessionState?) -> String {
        guard let parentID = session.subagent?.parentId else { return session.title }
        guard let parent = lookup(parentID) else { return label(session) }
        return "\(title(parent, lookup: lookup)) > \(label(session))"
    }
}

extension SessionState {
    var title: String {
        if let alias, !alias.isEmpty { return "@\(alias)" }
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty || trimmed == id || UUID(uuidString: trimmed) != nil { return "Untitled conversation" }
        return SessionNames.display(trimmed)
    }
}

struct SessionRuntime: Codable, Hashable {
    struct Location: Codable, Hashable {
        var workspace: String? = nil
        var surface: String? = nil
        var session: String? = nil
        var pane: String? = nil
    }

    let launcher: String
    var location: Location? = nil
    var focusable: Bool? = nil

    var hostName: String? {
        switch launcher {
        case "cmux": return "cmux"
        case "tmux": return "tmux"
        default: return nil
        }
    }
}

struct GoalEditorState: Equatable {
    enum Mode: Equatable {
        case newGoal
        case editGoal
        case budget
    }

    private(set) var sessionID: String?
    private(set) var mode: Mode?

    mutating func begin(_ mode: Mode, sessionID: String) {
        self.sessionID = sessionID
        self.mode = mode
    }

    mutating func select(sessionID: String) {
        if self.sessionID != sessionID { reset() }
    }

    mutating func reset() {
        sessionID = nil
        mode = nil
    }

    func canCommit(currentSessionID: String?) -> Bool {
        mode != nil && sessionID != nil && sessionID == currentSessionID
    }
}

struct LauncherOption: Decodable, Identifiable, Hashable {
    let id: String
    let label: String
    let agents: [String]
    let available: Bool
    let detail: String?
    /// Whether the launcher applies every creation setting. A terminal launcher
    /// takes only the folder, message, model and name.
    let sessionOptions: Bool

    enum CodingKeys: String, CodingKey { case id, label, agents, available, detail, sessionOptions }

    init(id: String, label: String? = nil, agents: [String] = [], available: Bool = true, detail: String? = nil, sessionOptions: Bool = false) {
        self.id = id
        self.label = label ?? id
        self.agents = agents
        self.available = available
        self.detail = detail
        self.sessionOptions = sessionOptions
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(String.self, forKey: .id)
        label = try container.decode(String.self, forKey: .label)
        agents = try container.decodeIfPresent([String].self, forKey: .agents) ?? []
        available = try container.decode(Bool.self, forKey: .available)
        detail = try container.decodeIfPresent(String.self, forKey: .detail)
        sessionOptions = try container.decodeIfPresent(Bool.self, forKey: .sessionOptions) ?? false
    }

    var isTerminal: Bool { !sessionOptions }
}

struct ProjectIdentity: Codable, Hashable {
    let id: String
    let displayName: String
    let rootPath: String
    let kind: String
    var archived: Bool? = nil
    var added: Bool? = nil
    var key: String? = nil
}

struct CheckoutIdentity: Codable, Hashable {
    let id: String?
    let path: String?
    let branch: String?
    let detachedHead: String?
    let isMain: Bool?
    let dirty: Bool?
}

struct QueueState: Decodable, Identifiable, Equatable {
	let operation: String?
    var sourceSessionId: String?
    let serviceTier: String?
    let outputSchema: RecordedJSON?
    let id: Int64
    var sessionId: String
    let target: String
    let message: String
    var shown: String? = nil
    let model: String?
    let status: String
    let attempts: Int
    let lastError: String?
    let queuedAt: String
    var heldBy: String? = nil
    let historical: Bool?
    let evidence: String
    var hostID: String? = nil
    var attachments: [QueueAttachment]? = nil
    var author: String? = nil
    var askId: String? = nil

    var listID: String { "\(hostID ?? "")/\(id)" }
    var hasAttachments: Bool { !(attachments ?? []).isEmpty }
    var shownMessage: String { shown.flatMap { $0.isEmpty ? nil : $0 } ?? message }

    var isHistorical: Bool {
        historical == true || status == "delivered" || status == "canceled"
    }

    var queuedDate: Date? { TimestampParser.date(queuedAt) }

    /// The send receipt for a queued message, worded as the daemon words it.
    func queuedReceipt(waitsOn who: String) -> String {
        guard heldBy == "waiting" else { return "Queued for \(target); sends when current turn ends." }
        return who == "you" ? "Queued for \(target), which is waiting on you; sends after you answer." : "Queued for \(target), which is waiting on \(who); sends after it's answered."
    }

    /// An unconfirmed live delivery is a neutral receipt, whatever retry state
    /// the queue holds it in.
    var outcomeLabel: String {
        switch (evidence, isHistorical) {
        case ("unknown", true): return "Never confirmed"
        case ("unknown", false): return "Submitted"
        case ("failed", true): return "Delivery failed"
        case ("transport_accepted", _): return "Transport accepted"
        default:
            switch status {
            case "dead": return "Delivery needs review"
            case "inflight": return "Sending"
            default: return status.capitalized
            }
        }
    }

    /// Why a pending message has not been delivered yet.
    func holdLabel(waitsOn who: String) -> String {
        switch heldBy {
        case "waiting": return "Held: this agent is waiting on \(who)"
        case "busy": return "Held: this agent is working"
        case "offline": return "Held: this agent is offline"
        case "unknown": return "Held: this agent's state is unknown"
        case "refused": return "Held: this agent refused to start"
        case "retrying": return "Held: waiting to retry"
        case "behind": return "Held: behind an earlier message"
        case "notLoaded": return "Held: this conversation is not loaded"
        case "hostUnreachable": return "Held: this agent's host is unreachable"
        default: return "Delivers on the next scan"
        }
    }
}

struct MessageTurnOptions: Codable, Equatable {
    var serviceTier: String? = nil
    var outputSchema: RecordedJSON? = nil

    var isEmpty: Bool { (serviceTier ?? "").isEmpty && outputSchema == nil }
}

indirect enum RecordedJSON: Codable, Equatable {
    case object([String: RecordedJSON]), array([RecordedJSON]), string(String), number(Double), bool(Bool), null
    init(from decoder: Decoder) throws {
        let value = try decoder.singleValueContainer()
        if value.decodeNil() { self = .null }
        else if let item = try? value.decode(Bool.self) { self = .bool(item) }
        else if let item = try? value.decode(String.self) { self = .string(item) }
        else if let item = try? value.decode(Double.self) { self = .number(item) }
        else if let item = try? value.decode([String: RecordedJSON].self) { self = .object(item) }
        else { self = .array(try value.decode([RecordedJSON].self)) }
    }
    func encode(to encoder: Encoder) throws {
        var value = encoder.singleValueContainer()
        switch self {
        case .object(let item): try value.encode(item)
        case .array(let item): try value.encode(item)
        case .string(let item): try value.encode(item)
        case .number(let item): try value.encode(item)
        case .bool(let item): try value.encode(item)
        case .null: try value.encodeNil()
        }
    }
    var formatted: String {
        let encoder = JSONEncoder(); encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        return (try? encoder.encode(self)).flatMap { String(data: $0, encoding: .utf8) } ?? ""
    }
}

struct ChannelState: Decodable, Identifiable, Equatable {
    var id: String { name }
    let name: String
    let members: [String]
    let memberDetails: [ChannelMemberState]?
}

struct ChannelMemberState: Decodable, Identifiable, Equatable {
    let id: String
    let display: String
}

struct RelayState: Decodable, Identifiable, Equatable {
    let handoff: String
    let pendingCount: Int64
    let lastError: String?
    let state: String
    let id: Int64
    let from: String
    let to: String
    let pattern: String
    let once: Bool
    let active: Bool
    let fireCount: Int64
    let lastFiredAt: String?
}

struct HistoryState: Decodable, Identifiable, Equatable {
    let id: Int64
    let createdAt: String
    let kind: String
    let sessionId: String?
    let sourceSessionId: String?
    let target: String?
    let source: String?
    let queueId: Int64?
    let message: String?
    var shown: String? = nil
    let result: String?
    let error: String?
    var evidence: String? = nil
    var operation: String? = nil

    var shownMessage: String? { shown.flatMap { $0.isEmpty ? nil : $0 } ?? message }
}

struct DaemonState: Decodable, Equatable {
    let running: Bool
    let pid: Int?
    let stale: Bool?
    let refreshError: String?
    var host: SessionHost? = nil
    var hosts: [HostHealth]? = nil

    /// The paired host a host-qualified session id names, for a session the
    /// snapshot has not listed yet.
    func pairedHost(owning sessionID: String) -> SessionHost? {
        guard let range = sessionID.range(of: "::") else { return nil }
        let hostID = String(sessionID[..<range.lowerBound])
        return hosts?.first { $0.id == hostID }.map { SessionHost(id: $0.id, name: $0.name, state: $0.state) }
    }
}

struct DashboardSnapshot: Decodable {
    let updatedAt: String
    let eventCursor: UInt64?
    let hostEpoch: String?
    let catalogSeq: UInt64?
    let daemon: DaemonState
    var surfaces: [SurfaceState]
    var sessions: [SessionState]
    var totalSessions: Int
    var nextCursor: String? = nil
    let queue: [QueueState]
    let channels: [ChannelState]
    let relays: [RelayState]
    let history: [HistoryState]
    let codexRecentHours: Int
    let busyDelivery: String?
    var rekeyed: [String: String]? = nil
    var signin: [SigninConsumerState]? = nil
    /// What this host's sessions call the person; an older host sends none.
    var person: PersonState? = nil
    /// Only a whole-catalog snapshot carries projects; a page leaves them out.
    var projects: [ProjectState]? = nil
    var leadReplacements: [LeadReplacement]? = nil
    /// What this host's decisions are built from; an older host sends none.
    var decisionsRev: String? = nil
    var tileOrder: TileOrderState? = nil

    func hasSamePresentation(as other: DashboardSnapshot) -> Bool {
        daemon == other.daemon &&
            surfaces == other.surfaces &&
            sessions == other.sessions &&
            totalSessions == other.totalSessions &&
            queue == other.queue &&
            channels == other.channels &&
            relays == other.relays &&
            history == other.history &&
            codexRecentHours == other.codexRecentHours &&
            busyDelivery == other.busyDelivery &&
            signin == other.signin &&
            person == other.person &&
            projects == other.projects &&
            leadReplacements == other.leadReplacements &&
            decisionsRev == other.decisionsRev &&
            tileOrder == other.tileOrder
    }

    // Sessions and surfaces change only through catalog events, so an older snapshot keeps the client's.
    func keepingCatalog(of current: DashboardSnapshot?, appliedThrough cursor: UInt64) -> DashboardSnapshot {
        guard let current, let catalogSeq, hostEpoch == current.hostEpoch, catalogSeq < cursor else { return self }
        var merged = self
        merged.sessions = current.sessions
        merged.totalSessions = current.totalSessions
        merged.surfaces = current.surfaces
        merged.decisionsRev = current.decisionsRev
        return merged
    }
}

struct ExchangeState: Decodable, Identifiable {
    let user: String
    var shown: String? = nil
    let assistant: String
    let timestamp: String
    var origin: String?
    var sender: String?
    var id: String { timestamp + user + assistant }
    var shownUser: String { shown.flatMap { $0.isEmpty ? nil : $0 } ?? user }

    var promptLabel: String {
        switch origin ?? "" {
        case "", "person": return "You"
        case "peer": return sender.map { "From \($0)" } ?? "From an agent"
        case "task-notification": return "Task notification"
        case "auto-continuation": return "Continued"
        case "agenthail-notice": return "Agenthail"
        default: return origin ?? "You"
        }
    }
}

struct ContextState: Decodable, Equatable {
    let usedTokens: Int64
    let contextWindow: Int64
    let cumulativeTokens: Int64?
    let compacting: Bool
    let compactionCount: Int
    let reclaimedTokens: Int64?
    let inputTokens: Int64?
    let cachedInputTokens: Int64?
    let outputTokens: Int64?
	let reasoningOutputTokens: Int64?
	let windowEstimated: Bool?
	let contextWindowSource: String?
	let updatedAt: String?
    let lastCompactedAt: String?

    var exceedsEstimatedWindow: Bool {
        windowEstimated == true && contextWindow > 0 && usedTokens > contextWindow
    }
	var fraction: Double? {
		guard contextWindow > 0, usedTokens <= contextWindow else { return nil }
		return Double(usedTokens) / Double(contextWindow)
	}
}

extension ContextState {
    enum Level { case normal, high, full }

    /// How full the window is, for the composer's ring: high from 80 percent,
    /// full from 95 or once an estimated window is overrun.
    var level: Level {
        guard let fraction else { return exceedsEstimatedWindow ? .full : .normal }
        return fraction >= 0.95 ? .full : fraction >= 0.8 ? .high : .normal
    }

    var spokenLabel: String {
        if compacting { return "Compacting context" }
        if let fraction { return "Context \(Int((fraction * 100).rounded())) percent used" }
        return "\(usedTokens.formatted(.number.notation(.compactName))) tokens of context used"
    }
}

struct ModelOption: Decodable, Identifiable, Equatable {
    let id: String
    let displayName: String
    let description: String?
    let `default`: Bool?
    let allowsCustom: Bool?
    let supportedReasoningEfforts: [String]?
    let defaultReasoningEffort: String?
}

struct SessionMetadata: Decodable {
    let context: ContextState?
    let goal: GoalState?
    let model: String?
    let models: [ModelOption]?
    var turnSettings: [TurnSetting]? = nil
    var compactSettings: [TurnSetting]? = nil
    let claudeRuns: [ClaudeRunObservation]?
    let claudeSubagents: [ClaudeSubagentLink]?
    var claudeSubagentsTotal: Int? = nil
    let errors: [String: String]?
}

struct ClaudeRunObservation: Decodable, Identifiable, Equatable {
    let recordPath: String
    let jobId: String
    let sessionId: String?
    let resumeSessionId: String?
    let runType: String?
    let providerState: String?
    let createdAt: String?
    let updatedAt: String?

    var id: String { recordPath.isEmpty ? jobId : recordPath }
}

struct ClaudeSubagentLink: Decodable, Identifiable, Equatable {
    let parentSessionId: String
    let agentId: String
    var agentType: String? = nil
    var description: String? = nil
    var toolUseId: String? = nil
    var depth: Int? = nil
    var working: Bool? = nil
    var lastActive: String? = nil
    let transcriptPath: String

    var id: String { agentId + transcriptPath }
}

struct SessionDetail: Decodable {
    var session: RawSession
    var archived: Bool? = nil
    var turnState: SessionTurnState? = nil
    var display: SessionDisplay? = nil
    let journalSeq: UInt64?
    var alias: String?
    var limitResume: LimitResumeState?
    var attention: RowAttention?
    var ask: SessionAsk?
    /// Present only when the timeline cannot be shown; otherwise the
    /// conversation is the timeline's items and exchangeCount counts it.
    let exchanges: [ExchangeState]?
    let exchangeCount: Int?
    var capabilities: Capabilities
    var readOnly: Bool
    var readOnlyReason: String
    var context: ContextState?
    var goal: GoalState?
    var model: String?
    var models: [ModelOption]?
    var turnSettings: [TurnSetting]?
    var compactSettings: [TurnSetting]?
    var claudeRuns: [ClaudeRunObservation]?
    var claudeSubagents: [ClaudeSubagentLink]?
    var claudeSubagentsTotal: Int?
    var metadataErrors: [String: String]?
    var timeline: SessionTimeline?
    let readSource: String?
    let readError: String?
    let transcriptWarning: String?
    let transcriptTruncated: Bool?
    let transcriptOriginalBytes: Int?
    let transcriptReturnedBytes: Int?
    var role: SessionRole?
    var remoteRole: SessionRole?

    var waitingPlace: WaitingPlace? {
        session.waitingOn.map { WaitingPlace($0, runtimeKind: session.runtimeKind, lifecycle: readOnly ? SessionLifecycle() : capabilities.lifecycle) }
    }
    var limitLabel: String? { limitResume?.label ?? session.usageLimit?.label }

    var liveState: SessionLiveState {
        get {
            SessionLiveState(name: session.name, alias: alias, status: session.status, lastActive: session.lastActive, cwd: session.cwd, transport: session.transport,
                             runtime: session.runtime, runtimeKind: session.runtimeKind, capabilities: capabilities, readOnly: readOnly, readOnlyReason: readOnlyReason,
                             waitingOn: session.waitingOn, backgroundTasks: session.backgroundTasks, usageLimit: session.usageLimit, turnStop: session.turnStop, limitResume: limitResume, activity: session.activity,
                             ask: ask, archived: archived, turnState: turnState, display: display)
        }
        set {
            (session.name, alias, session.status, session.lastActive, session.cwd, session.transport) = (newValue.name, newValue.alias, newValue.status, newValue.lastActive, newValue.cwd, newValue.transport)
            (session.runtime, session.runtimeKind, capabilities, readOnly, readOnlyReason) = (newValue.runtime, newValue.runtimeKind, newValue.capabilities, newValue.readOnly, newValue.readOnlyReason)
            (session.waitingOn, session.backgroundTasks, session.usageLimit, session.turnStop, limitResume, session.activity) = (newValue.waitingOn, newValue.backgroundTasks, newValue.usageLimit, newValue.turnStop, newValue.limitResume, newValue.activity)
            ask = newValue.ask
            (archived, turnState, display) = (newValue.archived, newValue.turnState, newValue.display)
        }
    }
}

/// What a session detail shares with the catalog snapshot and can change
/// while the session is open. The rest of the detail is its history.
struct SessionLiveState: Equatable {
    var name: String
    var alias: String?
    var status: String
    var lastActive: String
    var cwd: String?
    var transport: String?
    var runtime: SessionRuntime?
    var runtimeKind: String?
    var capabilities: Capabilities
    var readOnly: Bool
    var readOnlyReason: String
    var waitingOn: WaitingState?
    var backgroundTasks: BackgroundTasks?
    var usageLimit: UsageLimitState?
    var turnStop: TurnStopState?
    var limitResume: LimitResumeState?
    var activity: SessionActivity?
    var ask: SessionAsk?
    var archived: Bool?
    var turnState: SessionTurnState?
    var display: SessionDisplay?

    init(name: String, alias: String?, status: String, lastActive: String, cwd: String?, transport: String?, runtime: SessionRuntime?, runtimeKind: String?,
         capabilities: Capabilities, readOnly: Bool, readOnlyReason: String, waitingOn: WaitingState?, backgroundTasks: BackgroundTasks?, usageLimit: UsageLimitState?,
         turnStop: TurnStopState? = nil, limitResume: LimitResumeState?, activity: SessionActivity? = nil, ask: SessionAsk? = nil,
         archived: Bool? = nil, turnState: SessionTurnState? = nil, display: SessionDisplay? = nil) {
        (self.name, self.alias, self.status, self.lastActive, self.cwd, self.transport, self.runtime) = (name, alias, status, lastActive, cwd, transport, runtime)
        (self.runtimeKind, self.capabilities, self.readOnly, self.readOnlyReason) = (runtimeKind, capabilities, readOnly, readOnlyReason)
        (self.waitingOn, self.backgroundTasks, self.usageLimit, self.turnStop, self.limitResume, self.activity) = (waitingOn, backgroundTasks, usageLimit, turnStop, limitResume, activity)
        self.ask = ask
        (self.archived, self.turnState, self.display) = (archived, turnState, display)
    }

    /// The snapshot's state. A snapshot without lastActive keeps the one loaded.
    init(_ live: SessionState, lastActive loaded: String) {
        self.init(name: live.name, alias: live.alias, status: live.status, lastActive: live.lastActive ?? loaded, cwd: live.cwd, transport: live.transport,
                  runtime: live.runtime, runtimeKind: live.runtimeKind, capabilities: live.capabilities, readOnly: live.isReadOnly, readOnlyReason: live.readOnlyReason ?? "",
                  waitingOn: live.waitingOn, backgroundTasks: live.backgroundTasks, usageLimit: live.usageLimit, turnStop: live.turnStop, limitResume: live.limitResume, activity: live.activity, ask: live.ask,
                  archived: live.archived ?? false, turnState: live.turnState, display: live.display)
    }
}

struct RawSession: Decodable {
    var id: String
    let surface: String
    var name: String
    var status: String
    var lastActive: String
    let source: String?
    var transport: String?
    var cwd: String?
    var runtime: SessionRuntime?
    var waitingOn: WaitingState? = nil
    var backgroundTasks: BackgroundTasks? = nil
    var usageLimit: UsageLimitState? = nil
    var turnStop: TurnStopState? = nil
    var activity: SessionActivity? = nil
    var runtimeKind: String? = nil

    func workingLabel(now: Date) -> String { activity?.workingLabel(now: now) ?? "Working" }
}

struct GoalState: Decodable {
    let objective: String
    let status: String
    let timeUsedSeconds: Int?
    let tokensUsed: Int?
    let tokenBudget: Int?
    let createdAt: String?
    let updatedAt: String?
    let reason: String?

    var displayStatus: String {
        switch status {
        case "active": return "Active"
        case "paused": return "Paused"
        case "blocked", "usageLimited", "budgetLimited": return "Needs you"
        case "complete": return "Complete"
        default: return status.capitalized
        }
    }

    var needsAttention: Bool {
        ["blocked", "usageLimited", "budgetLimited"].contains(status)
    }

    enum CodingKeys: String, CodingKey {
        case objective, status, timeUsedSeconds, tokensUsed, tokenBudget, createdAt, updatedAt, reason
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        objective = try container.decode(String.self, forKey: .objective)
        status = try container.decode(String.self, forKey: .status)
        timeUsedSeconds = try container.decodeIfPresent(Int.self, forKey: .timeUsedSeconds)
        tokensUsed = try container.decodeIfPresent(Int.self, forKey: .tokensUsed)
        tokenBudget = try container.decodeIfPresent(Int.self, forKey: .tokenBudget)
        createdAt = try container.decodeIfPresent(String.self, forKey: .createdAt)
        updatedAt = try container.decodeIfPresent(String.self, forKey: .updatedAt)
        reason = try container.decodeIfPresent(String.self, forKey: .reason).flatMap { $0.isEmpty ? nil : $0 }
    }
}

struct DeviceState: Codable, Identifiable {
    let id: String
    let name: String
    let scopes: [String]
    let createdAt: String
    let lastSeenAt: String?
    let revokedAt: String?
    let pushEnabled: Bool
}

struct DeviceListResponse: Decodable {
    let devices: [DeviceState]
}

struct RemoteAccessState: Decodable {
    let enabled: Bool
    let desired: Bool
    let provider: String
    let url: String?
    let dnsName: String?
    let port: Int
    let error: String?
}

struct DashboardConfigState: Decodable {
    let listen: String
    let codexRecentHours: Int
    let busyDelivery: String
    var resumeAfterLimit: Bool? = nil
    var moveAfterLimit: Bool? = nil
}

/// `set` is false while the name is the host account's own.
struct PersonState: Decodable, Equatable {
    let name: String
    let set: Bool
}

/// The person-name field: it shows the name the person set, and saves only a
/// non-empty change, so clearing it never resets the name by accident.
enum PersonNameDraft {
    static func field(for person: PersonState) -> String { person.set ? person.name : "" }

    static func submission(_ draft: String, current: PersonState) -> String? {
        let name = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty, !(current.set && name == current.name) else { return nil }
        return name
    }
}

/// Whether each Claude config folder starts Remote Control in new sessions.
/// `atStartup` is nil when the folder leaves it to Claude's default.
struct ClaudeRemoteControlState: Decodable, Equatable {
    struct Root: Decodable, Equatable, Identifiable {
        let root: String
        let name: String
        let atStartup: Bool?
        let problem: String?
        var id: String { root }
    }

    let available: Bool
    let roots: [Root]
}

struct DashboardSettingsState: Decodable {
    let dashboard: DashboardConfigState
    let remoteAccess: RemoteAccessState
    let notifications: NotificationStatusState
    var claudeDefaultRoot: String? = nil
    var claudeRoots: [String]? = nil
    var agents: [AgentSwitchState]? = nil
}

struct AgentSwitchState: Decodable, Identifiable, Equatable {
    let id: String
    let label: String
    let mode: String
    let state: String
    var detail: String? = nil
}

struct NotificationPreferenceState: Decodable, Identifiable, Equatable {
    let id: String
    let title: String
    let detail: String
    let value: Bool
}

struct NotificationPreferencesResponse: Decodable {
    let preferences: [NotificationPreferenceState]
}

struct NotificationStatusState: Decodable {
    let enabled: Bool
    let available: Bool
    let authorization: String
    let authorized: Bool
    let alerts: Bool
    let sounds: Bool
    let error: String?
}

struct HistoryPageResponse: Decodable {
    let items: [HistoryState]
    let hasMore: Bool
    let nextBefore: Int64
    let kinds: [String]
}

struct SigninProfileState: Codable, Identifiable, Equatable {
    let id: String
    let label: String
    let browser: String
    let profile: String
    let createdAt: String
}

struct SigninConsumerState: Codable, Identifiable, Equatable {
    let id: String
    let label: String
    let purpose: String
    let profileId: String?
    let mode: String
    let browser: String?
    let browserLabel: String?
    let profile: String?
    let profileName: String?
    let problem: String?
    let unavailable: String?

    var choice: String {
        switch mode {
        case "off": return "none"
        case "profile": return profileId ?? "auto"
        default: return "auto"
        }
    }

    var resolvedLabel: String {
        if mode == "off" { return "Off. Reads no cookies." }
        guard let browserLabel, !browserLabel.isEmpty else { return "Uses the system default browser." }
        let profile = profile ?? ""
        if mode == "profile" { return "\(profileName ?? profile): \(browserLabel) · \(profile)." }
        let named = profileName.map { $0 == profile ? "" : " (\($0))" } ?? ""
        let place = browser == "safari" ? "Safari" : "\(browserLabel) · \(profile)\(named)"
        return "Automatic: \(place), the system default browser."
    }
}

struct SigninDetectedProfile: Codable, Identifiable, Equatable {
    let profile: String
    let name: String
    let profileId: String?

    var id: String { profile }
    var choiceLabel: String { name == profile ? name : "\(name) (\(profile))" }
}

struct SigninBrowserState: Codable, Identifiable, Equatable {
    let browser: String
    let label: String
    let available: Bool
    let detail: String?
    let profiles: [SigninDetectedProfile]

    var id: String { browser }
    var addableProfiles: [SigninDetectedProfile] { profiles.filter { $0.profileId == nil } }
}

/// The daemon's macOS privacy grants, which only the daemon can read.
struct PermissionsState: Codable, Equatable {
    let supported: Bool
    let holder: String?
    let grants: [PermissionGrant]
    let problem: String?

    var needsAttention: Bool { problem != nil || grants.contains { $0.state != "granted" } }
}

struct PermissionGrant: Codable, Equatable, Identifiable {
    let name: String
    let target: String?
    let targetName: String?
    let state: String
    let pane: String
    let url: String

    var id: String { name + (target ?? "") }
    var title: String { targetName.map { "\(name) of \($0)" } ?? name }
    var stateLabel: String {
        switch state {
        case "granted": "Granted"
        case "missing": "Missing"
        case "denied": "Denied"
        case "target_not_running": "Not checked: \(targetName ?? "the app") is not running"
        default: "Unknown"
        }
    }
}

struct PermissionsRequestResponse: Codable {
    let asked: Bool
}

struct SigninState: Codable, Equatable {
    let profiles: [SigninProfileState]
    let consumers: [SigninConsumerState]
    let browsers: [SigninBrowserState]

    func browserLabel(_ browser: String) -> String {
        browsers.first { $0.browser == browser }?.label ?? browser
    }

    var addableBrowsers: [SigninBrowserState] { browsers.filter { $0.available && !$0.addableProfiles.isEmpty } }
    var unavailableBrowsers: [SigninBrowserState] { browsers.filter { !$0.available } }
}

struct SigninProfileResponse: Decodable {
    let profile: SigninProfileState?
}

struct LoginLinkResponse: Decodable {
    let url: String
    let expiresAt: String
}

struct PairingResponse: Decodable {
    let id: String
    let expiresAt: String
    let pairingURL: String
    let endpoint: String
    let secret: String
    let scopes: [String]
}

struct PairingStatusResponse: Decodable {
    struct Device: Decodable {
        let name: String
    }

    let id: String
    let state: String
    let device: Device?
}

struct PairedDeviceResponse: Decodable {
    struct Host: Decodable {
        let id: String
        let name: String
    }
    let device: DeviceState
    let token: String
    let `protocol`: Int
    let host: Host
}

struct AgenthailEvent: Decodable {
    let id: UInt64
    let type: String
    let timestamp: String
    let entityId: String?
    var source: String? = nil

    private enum CodingKeys: String, CodingKey {
        case id, type, timestamp, entityId, data
    }

    private struct EventSource: Decodable {
        let source: String?
    }

    init(id: UInt64, type: String, timestamp: String, entityId: String?) {
        self.id = id
        self.type = type
        self.timestamp = timestamp
        self.entityId = entityId
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(UInt64.self, forKey: .id)
        type = try container.decode(String.self, forKey: .type)
        timestamp = try container.decode(String.self, forKey: .timestamp)
        entityId = try container.decodeIfPresent(String.self, forKey: .entityId)
        source = type == "settings.updated" ? (try? container.decodeIfPresent(EventSource.self, forKey: .data))?.source : nil
    }
}

struct SessionTimeline: Decodable {
    let nextBefore: Int64?
    var items: [TimelineItem]
    let source: String?
    let truncated: Bool
    var unavailableReason: String?
}

struct SessionAttachment: Decodable, Equatable, Hashable {
    let id: String
    let mediaType: String
    let width: Int?
    let height: Int?
    let bytes: Int?
    var name: String? = nil

    var isImage: Bool { mediaType.hasPrefix("image/") }

    var aspectRatio: CGFloat? {
        guard let width, let height, width > 0, height > 0 else { return nil }
        return CGFloat(width) / CGFloat(height)
    }

    static let placeholderRatio: CGFloat = 220.0 / 140.0
    static let boxRatios: ClosedRange<CGFloat> = 0.5...4

    static func boxRatio(_ ratio: CGFloat) -> CGFloat {
        min(max(ratio, boxRatios.lowerBound), boxRatios.upperBound)
    }

    static func ratio(of image: CGImage?) -> CGFloat? {
        guard let image, image.height > 0 else { return nil }
        return CGFloat(image.width) / CGFloat(image.height)
    }

    static func thumbnail(_ data: Data, maxPixels: Int = 2048) -> CGImage? {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil) else { return nil }
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: maxPixels,
        ]
        return CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary)
    }

    static func maxWidth(_ ratio: CGFloat, width: CGFloat, height maxHeight: CGFloat) -> CGFloat {
        min(width, maxHeight * ratio)
    }
}

// A file sent with a message that the agent received as a stored path. The
// path is on the host that owns the session.
struct AttachedFile: Decodable, Equatable, Hashable {
    let name: String
    var path = ""
    var bytes: Int64? = nil

    var sizeLabel: String? { bytes.map { ByteCountFormatter.string(fromByteCount: $0, countStyle: .file) } }
}

struct SessionStreamItem: Decodable {
    let itemId: String
    var version: UInt64
    let op: String
    let kind: String
    let turnId: String?
    let callId: String?
    var ts: String
    var body: String?
    let context: ContextState?
    let goal: GoalState?
    let role: String?
    let sender: String?
    let title: String?
    let status: String?
    var resetsAt: String? = nil
    var truncated: Bool
    let truncationReason: String?
    let bodyRef: String?
    let reason: String?
    let attachment: SessionAttachment?
    let files: [AttachedFile]?
    var commands: [RuntimeCommand]? = nil
    var unavailable: String? = nil
}

/// A command the session's runtime runs, as the composer offers it. `insert`
/// is the text it puts in the prompt, so clients never branch on the runtime.
struct RuntimeCommand: Decodable, Equatable, Sendable {
    var name: String
    var description: String
    var argumentHint: String
    var insert: String
}

/// The runtime commands a session can run now; `unavailable` says why there
/// are none when its route cannot run them.
struct RuntimeCommands: Decodable, Equatable, Sendable {
    var commands: [RuntimeCommand]
    var unavailable: String
}

struct SessionStreamBody: Decodable {
    let sessionId: String
    let bodyRef: String
    let version: UInt64?
    let start: Int
    let end: Int
    let total: Int
    let body: String
    let truncated: Bool
}

struct RetainedBodyResult {
    let text: String
    let error: String?
}

struct SessionStreamEvent: Decodable {
    let stream: String
    let sessionId: String
    let seq: UInt64
    let type: String
    let data: SessionStreamItem
    /// The row as a session page reads it; absent for rows a page leaves out.
    var item: TimelineItem? = nil
}

struct SessionStreamWire: Decodable {
    var stream: String? = nil
    var sessionId: String? = nil
    let seq: UInt64
    var type: String? = nil
    var data: SessionStreamItem? = nil
    var item: TimelineItem? = nil
    var itemId: String? = nil
    var from: Int? = nil
    var text: String? = nil
    var version: UInt64? = nil
    var ts: String? = nil
}

/// A connection's copy of each streamed row. A stream sends a row whole the
/// first time its connection sees it and only the bytes it gained after that;
/// `from` counts the UTF-8 bytes the connection holds for the row.
struct SessionStreamRebuild {
    enum Outcome {
        case row(SessionStreamEvent)
        case resync
        case skip
    }

    /// The rows one connection remembers. A row let go that is appended to
    /// again asks for a resync, which sends it whole.
    static let rowLimit = 512

    private var rows: [String: (event: SessionStreamEvent, bytes: Int, touched: UInt64)] = [:]
    private var clock: UInt64 = 0

    var count: Int { rows.count }

    private mutating func keep(_ id: String, _ event: SessionStreamEvent, bytes: Int) {
        clock += 1
        rows[id] = (event, bytes, clock)
        guard rows.count > Self.rowLimit, let oldest = rows.min(by: { $0.value.touched < $1.value.touched })?.key else { return }
        rows[oldest] = nil
    }

    mutating func apply(_ wire: SessionStreamWire) -> Outcome {
        if wire.type == "append" {
            guard let id = wire.itemId, let from = wire.from, let text = wire.text, let held = rows[id], held.bytes == from else { return .resync }
            var data = held.event.data
            let body = (data.body ?? "") + text
            data.body = body
            data.version = wire.version ?? data.version
            data.ts = wire.ts ?? data.ts
            data.truncated = false
            var item = held.event.item
            if var current = item {
                current.text = body
                if let ts = wire.ts { current.timestamp = ts }
                current.truncated = false
                item = current
            }
            let event = SessionStreamEvent(stream: held.event.stream, sessionId: held.event.sessionId, seq: wire.seq, type: "item", data: data, item: item)
            keep(id, event, bytes: from + text.utf8.count)
            return .row(event)
        }
        guard let data = wire.data else { return .skip }
        let event = SessionStreamEvent(stream: wire.stream ?? "", sessionId: wire.sessionId ?? "", seq: wire.seq, type: wire.type ?? "item", data: data, item: wire.item)
        if data.op == "remove" {
            rows[data.itemId] = nil
        } else if !data.itemId.isEmpty {
            keep(data.itemId, event, bytes: (data.body ?? "").utf8.count)
        }
        return .row(event)
    }
}

struct CatalogStreamEvent: Decodable {
    let stream: String
    let seq: UInt64
    let type: String
    let data: CatalogStreamData
}

struct CatalogStreamData: Decodable {
    let session: SessionState?
    let sessionId: String?
    let surface: String?
    let health: String?
    let detail: String?
    let runtime: SurfaceRuntime?
    let queueCount: Int?
    let reason: String?
    let rekeyedTo: String?
    let rev: String?
}

struct TimelineItem: Decodable, Identifiable, Equatable {
    let id: String
    let kind: String
    let role: String?
    let title: String
    var text: String
    var timestamp: String?
    let callId: String?
    let status: String?
    var truncated: Bool
    let truncationReason: String?
    let bodyRef: String?
    var attachment: SessionAttachment? = nil
    var sender: String? = nil
    var files: [AttachedFile]? = nil
    var resetsAt: String? = nil
    var turnId: String? = nil
    var agent: AgentMessage? = nil
    var shown: String? = nil
    var agentText: String? = nil

    var copiedText: String { agentText ?? text }

    /// Model input a provider injected, such as project instructions or hook
    /// context, rather than conversation.
    var isInstructions: Bool {
        kind == "instructions" || ((kind == "message" || kind == "text") && (role == "developer" || role == "system"))
    }

    /// A notice's text with the time its usage limit resets, when it reports one.
    var noticeText: String {
        let text = self.text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let resetsAt, let date = TimestampParser.date(resetsAt) else { return text }
        return "\(text) Resets \(date.formatted(date: .abbreviated, time: .shortened))."
    }
}

extension TimelineItem {
    private enum CodingKeys: String, CodingKey {
        case id, kind, role, title, text, timestamp, callId, status, truncated, truncationReason, bodyRef, attachment, sender, files, resetsAt, turnId, agent, shown
    }

    /// An Agenthail notice reads as its line for the person, as the dashboard shows it.
    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let shown = try container.decodeIfPresent(String.self, forKey: .shown).flatMap { $0.isEmpty ? nil : $0 }
        let text = try container.decode(String.self, forKey: .text)
        self.init(
            id: try container.decode(String.self, forKey: .id),
            kind: try container.decode(String.self, forKey: .kind),
            role: try container.decodeIfPresent(String.self, forKey: .role),
            title: try container.decode(String.self, forKey: .title),
            text: shown ?? text,
            timestamp: try container.decodeIfPresent(String.self, forKey: .timestamp),
            callId: try container.decodeIfPresent(String.self, forKey: .callId),
            status: try container.decodeIfPresent(String.self, forKey: .status),
            truncated: try shown == nil && container.decode(Bool.self, forKey: .truncated),
            truncationReason: try container.decodeIfPresent(String.self, forKey: .truncationReason),
            bodyRef: try shown == nil ? container.decodeIfPresent(String.self, forKey: .bodyRef) : nil,
            attachment: try container.decodeIfPresent(SessionAttachment.self, forKey: .attachment),
            sender: try container.decodeIfPresent(String.self, forKey: .sender),
            files: try container.decodeIfPresent([AttachedFile].self, forKey: .files),
            resetsAt: try container.decodeIfPresent(String.self, forKey: .resetsAt),
            turnId: try container.decodeIfPresent(String.self, forKey: .turnId),
            agent: try container.decodeIfPresent(AgentMessage.self, forKey: .agent),
            shown: shown,
            agentText: shown == nil ? nil : text
        )
    }
}

struct SessionSearchResponse: Decodable {
    let results: [SessionSearchItem]
    let remoteError: String?
}
struct SessionSearchItem: Decodable, Identifiable {
    var id: String { session.id }
    var session: SessionState
    let snippet: String?
}

struct UploadedAttachment: Codable, Hashable, Sendable {
    let id: String
    let name: String
    let mediaType: String
    let bytes: Int64
}

struct QueueAttachment: Decodable, Equatable {
    let id: String
    let name: String
    let mediaType: String
    let bytes: Int64
    var width: Int? = nil
    var height: Int? = nil
    var missing: Bool? = nil

    var upload: UploadedAttachment { UploadedAttachment(id: id, name: name, mediaType: mediaType, bytes: bytes) }
}

struct CancelledQueueItem: Decodable, Equatable {
    var message: String? = nil
    var attachments: [QueueAttachment]? = nil
}

/// A tool approval, questions, or an MCP server's request for input that an
/// open turn waits on a person for.
struct SessionRequest: Decodable, Hashable, Identifiable {
    struct Option: Decodable, Hashable {
        let id: String
        let label: String
        let description: String
    }

    struct Link: Decodable, Hashable {
        let title: String
        let url: String
    }

    struct Question: Decodable, Hashable {
        let question: String
        let header: String
        let multiSelect: Bool
        let options: [Option]
        var suggested: Int? = nil
        var links: [Link]? = nil
        var detail: String? = nil
    }

    struct Action: Decodable, Hashable {
        let id: String
        let title: String
    }

    let id: String
    let kind: String
    let tool: String
    var title: String? = nil
    var displayName: String? = nil
    var description: String? = nil
    var reason: String? = nil
    var blockedPath: String? = nil
    var questions: [Question]? = nil
    let alwaysAllow: Bool
    var input: String? = nil
    var detail: String? = nil
    var elicitation: Elicitation? = nil
    /// The project's current lead when this request is from a lead a restart replaced.
    var replacedBy: String? = nil
    var actions: [Action] = []
    var createdAt: String? = nil
    var optionsOnly = false
    var deadline: String? = nil

    var isQuestion: Bool { kind == "question" }
    var isAsk: Bool { kind == "ask" }
    var usesPager: Bool { isQuestion || isAsk }
    var summary: String { [title, displayName].compactMap { $0 }.first { !$0.isEmpty } ?? tool }

    private enum CodingKeys: String, CodingKey {
        case id, kind, tool, title, displayName, description, reason, blockedPath, questions, alwaysAllow, input, detail, elicitation, replacedBy, actions, createdAt, optionsOnly, deadline
    }

    init(id: String, kind: String, tool: String, title: String? = nil, questions: [Question]? = nil, alwaysAllow: Bool = false, input: String? = nil, actions: [Action] = []) {
        (self.id, self.kind, self.tool, self.title, self.questions, self.alwaysAllow, self.input, self.actions) = (id, kind, tool, title, questions, alwaysAllow, input, actions)
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(String.self, forKey: .id)
        kind = try container.decode(String.self, forKey: .kind)
        tool = try container.decode(String.self, forKey: .tool)
        title = try container.decodeIfPresent(String.self, forKey: .title)
        displayName = try container.decodeIfPresent(String.self, forKey: .displayName)
        description = try container.decodeIfPresent(String.self, forKey: .description)
        reason = try container.decodeIfPresent(String.self, forKey: .reason)
        blockedPath = try container.decodeIfPresent(String.self, forKey: .blockedPath)
        questions = try container.decodeIfPresent([Question].self, forKey: .questions)
        elicitation = try container.decodeIfPresent(Elicitation.self, forKey: .elicitation)
        alwaysAllow = try container.decodeIfPresent(Bool.self, forKey: .alwaysAllow) ?? false
        replacedBy = try container.decodeIfPresent(String.self, forKey: .replacedBy)
        actions = try container.decodeIfPresent([Action].self, forKey: .actions) ?? []
        createdAt = try container.decodeIfPresent(String.self, forKey: .createdAt)
        optionsOnly = try container.decodeIfPresent(Bool.self, forKey: .optionsOnly) ?? false
        deadline = try container.decodeIfPresent(String.self, forKey: .deadline)
        detail = try container.decodeIfPresent(String.self, forKey: .detail)
        if let raw = try container.decodeIfPresent(RequestInput.self, forKey: .input), let data = try? JSONEncoder().encode(raw) {
            input = String(data: data, encoding: .utf8)
        }
    }
}

/// An MCP server's request for input: a form of flat fields, or in url mode a
/// link for the person to open.
struct Elicitation: Decodable, Hashable {
    struct Option: Decodable, Hashable {
        let value: String
        let label: String
    }

    /// One form field. `type` is string, number, integer or boolean; a string
    /// with options takes one of their values, or with `multiSelect` a list.
    struct Field: Decodable, Hashable {
        let name: String
        let title: String
        let description: String
        let type: String
        let required: Bool
        let multiSelect: Bool
        var options: [Option]? = nil
        var initial: ElicitationValue? = nil

        var label: String { title.isEmpty ? name : title }

        private enum CodingKeys: String, CodingKey {
            case name, title, description, type, required, multiSelect, options
            case initial = "default"
        }

        init(name: String, title: String = "", description: String = "", type: String = "string", required: Bool = false, multiSelect: Bool = false, options: [Option]? = nil, initial: ElicitationValue? = nil) {
            (self.name, self.title, self.description, self.type, self.required, self.multiSelect, self.options, self.initial) = (name, title, description, type, required, multiSelect, options, initial)
        }

        init(from decoder: Decoder) throws {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            name = try container.decode(String.self, forKey: .name)
            title = try container.decodeIfPresent(String.self, forKey: .title) ?? ""
            description = try container.decodeIfPresent(String.self, forKey: .description) ?? ""
            type = try container.decodeIfPresent(String.self, forKey: .type) ?? "string"
            required = try container.decodeIfPresent(Bool.self, forKey: .required) ?? false
            multiSelect = try container.decodeIfPresent(Bool.self, forKey: .multiSelect) ?? false
            options = try container.decodeIfPresent([Option].self, forKey: .options)
            initial = try? container.decodeIfPresent(ElicitationValue.self, forKey: .initial)
        }
    }

    let server: String
    let message: String
    let mode: String
    var url: String? = nil
    var fields: [Field]? = nil
}

/// A value an MCP form field takes.
enum ElicitationValue: Codable, Hashable, Sendable {
    case string(String), number(Double), bool(Bool), strings([String])

    init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        if let value = try? container.decode(Bool.self) { self = .bool(value) }
        else if let value = try? container.decode(Double.self) { self = .number(value) }
        else if let value = try? container.decode(String.self) { self = .string(value) }
        else { self = .strings(try container.decode([String].self)) }
    }

    func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        switch self {
        case .string(let value): try container.encode(value)
        case .number(let value): try container.encode(value)
        case .bool(let value): try container.encode(value)
        case .strings(let value): try container.encode(value)
        }
    }
}

struct RequestDecision: Encodable, Hashable, Sendable {
    var choices: [String]
    var answers: [String: String]? = nil
    var message: String? = nil
    var content: [String: ElicitationValue]? = nil

    static let allow = choose("allow")
    static let deny = choose("deny")
    static func choose(_ id: String, message: String? = nil) -> RequestDecision { RequestDecision(choices: [id], message: message) }
    static func form(_ content: [String: ElicitationValue], fields: [Elicitation.Field]) -> RequestDecision {
        RequestDecision(choices: ["allow"], content: fields.isEmpty ? nil : content)
    }
}

/// A session's open requests, oldest first, and the permission mode it runs
/// in, empty when it runs in its settings' default.
struct SessionRequests: Decodable, Hashable {
    let permissionMode: String
    let requests: [SessionRequest]

    /// The requests without one the daemon called already answered or
    /// expired, so its card goes at once rather than staying clickable.
    func removing(_ id: String) -> SessionRequests {
        SessionRequests(permissionMode: permissionMode, requests: requests.filter { $0.id != id })
    }
}

/// A request's tool input, kept only to show it as JSON.
private indirect enum RequestInput: Codable {
    case string(String), number(Double), bool(Bool), null
    case array([RequestInput]), object([String: RequestInput])

    init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        if container.decodeNil() { self = .null }
        else if let value = try? container.decode(Bool.self) { self = .bool(value) }
        else if let value = try? container.decode(Double.self) { self = .number(value) }
        else if let value = try? container.decode(String.self) { self = .string(value) }
        else if let value = try? container.decode([RequestInput].self) { self = .array(value) }
        else { self = .object(try container.decode([String: RequestInput].self)) }
    }

    func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        switch self {
        case .string(let value): try container.encode(value)
        case .number(let value): try container.encode(value)
        case .bool(let value): try container.encode(value)
        case .null: try container.encodeNil()
        case .array(let value): try container.encode(value)
        case .object(let value): try container.encode(value)
        }
    }
}


enum QueueTakeBack {
    /// Queued messages go back ahead of the draft, oldest first, as they would have been sent.
    static func text(queued: [String], draft: String) -> String {
        let parts = queued.filter { !$0.isEmpty } + (draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? [] : [draft])
        return parts.joined(separator: "\n\n")
    }
}

struct ComposerStash: Equatable {
    var text: String
    var attachments: [ComposerAttachment]
}

struct PromptItem: Decodable, Equatable, Identifiable {
    var id: String { sessionId + "/" + itemId }
    var sessionId: String
    let itemId: String
    let turnId: String?
    let ts: String
    let text: String

    var sentAt: Date? {
        TimestampParser.date(ts)
    }
}

struct PromptsPage: Decodable {
    let prompts: [PromptItem]
    let nextBefore: String?
}

/// Steps through what a session's composer has sent, newest first, with the
/// draft in progress kept aside until the person steps back past the newest.
struct PromptHistory: Equatable {
    private(set) var entries: [String] = []
    private(set) var position: Int?
    private var draft = ""

    var isBrowsing: Bool { position != nil }

    mutating func replace(_ texts: [String]) {
        var seen = Set<String>()
        entries = texts.filter { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && seen.insert($0).inserted }
        if let position, position >= entries.count { self.position = entries.isEmpty ? nil : entries.count - 1 }
    }

    mutating func older(from current: String) -> String? {
        let next = (position ?? -1) + 1
        guard next < entries.count else { return nil }
        if position == nil { draft = current }
        position = next
        return entries[next]
    }

    mutating func newer() -> String? {
        guard let position else { return nil }
        if position == 0 {
            self.position = nil
            return draft
        }
        self.position = position - 1
        return entries[position - 1]
    }

    mutating func stopBrowsing() {
        position = nil
        draft = ""
    }
}
