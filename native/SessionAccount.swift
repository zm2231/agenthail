import Foundation
import Observation

struct SessionAccountSetting: Decodable, Equatable {
    struct Choice: Decodable, Equatable {
        var account: String? = nil
        var label: String? = nil
        var prefix: String? = nil
        var source: String? = nil

        var name: String {
            guard let account, !account.isEmpty else { return "Automatic" }
            return label.flatMap { $0.isEmpty ? nil : $0 } ?? account
        }
    }

    struct Option: Decodable, Equatable {
        let account: String
        var label: String? = nil
        var room: Bool? = nil

        var name: String { label.flatMap { $0.isEmpty ? nil : $0 } ?? account }
    }

    struct OptionsProblem: Decodable, Equatable {
        let problem: String
        let message: String
        var fix: String? = nil
    }

    let provider: String
    let proxy: String
    let current: Choice
    var project: Choice? = nil
    var options: [Option]? = nil
    var optionsProblem: OptionsProblem? = nil
}

struct SessionAccountReading: Decodable, Equatable {
    var account: SessionAccountSetting? = nil
    var unavailable: [String: String]? = nil

    var why: String? { account == nil ? unavailable?["account"] : nil }
}

struct SessionAccountMenu: Equatable {
    struct Item: Equatable, Identifiable {
        // "" follows the project; "auto" lets the proxy pick.
        let id: String
        let title: String
    }

    static let followProject = ""
    static let automatic = "auto"

    let items: [Item]
    let selected: String
    let value: String
    let note: String?

    init(_ setting: SessionAccountSetting) {
        note = setting.optionsProblem.map { problem in
            [problem.message, problem.fix ?? ""].filter { !$0.isEmpty }.joined(separator: " ").replacingOccurrences(of: "`", with: "")
        }
        let current = setting.current
        var items = [Item(id: Self.followProject, title: "Project default (\(setting.project?.name ?? "Automatic"))"),
                     Item(id: Self.automatic, title: "Automatic")]
        for option in setting.options ?? [] {
            items.append(Item(id: option.account, title: option.name + (option.room.map { $0 ? " · has room" : " · no room" } ?? "")))
        }
        let pinned = current.account.flatMap { $0.isEmpty ? nil : $0 }
        switch current.source {
        case "session":
            selected = pinned ?? Self.automatic
            if let pinned, !items.contains(where: { $0.id == pinned }) {
                items.append(Item(id: pinned, title: current.name))
            }
        default:
            selected = Self.followProject
        }
        self.items = items
        value = Self.value(current)
    }

    static func value(_ current: SessionAccountSetting.Choice) -> String {
        switch current.source {
        case "session": return current.name + " (this session)"
        case "project": return current.name + " (project)"
        default: return current.name
        }
    }
}

struct ProjectAccountPin: Decodable, Hashable {
    var proxy: String? = nil
    var account: String? = nil
    var prefix: String? = nil
    var label: String? = nil

    var name: String {
        guard let account, !account.isEmpty else { return "Automatic" }
        return label.flatMap { $0.isEmpty ? nil : $0 } ?? account
    }
}

struct ProjectAccountChoices: Equatable {
    struct Item: Equatable, Identifiable {
        let proxy: String
        let account: String
        let name: String
        let title: String
        var id: String { proxy + "\u{0}" + account }
    }

    static let providers = ["claude", "codex"]
    static let automatic = ""

    let provider: String
    let items: [Item]
    let selected: String

    init(provider: String, report: UsageReport?, pin: ProjectAccountPin?) {
        self.provider = provider
        let proxies = (report?.sets ?? []).filter { $0.provider == "proxy" && $0.local != false }
        let several = Set(proxies.compactMap(\.name)).count > 1
        var items: [Item] = []
        for set in proxies {
            guard let proxy = set.name else { continue }
            for account in set.accounts ?? [] where account.provider == provider && account.status != "disabled" {
                let name = account.label.isEmpty ? account.id : account.label
                let room = account.room.map { $0 ? " · has room" : " · no room" } ?? ""
                items.append(Item(proxy: proxy, account: account.id, name: name, title: name + room + (several ? " (\(proxy))" : "")))
            }
        }
        if let pin, let account = pin.account, !account.isEmpty {
            let item = Item(proxy: pin.proxy ?? "", account: account, name: pin.name, title: pin.name)
            if !items.contains(where: { $0.account == account && ($0.proxy == item.proxy || item.proxy.isEmpty) }) { items.append(item) }
            selected = items.first { $0.account == account && ($0.proxy == item.proxy || item.proxy.isEmpty) }?.id ?? item.id
        } else {
            selected = Self.automatic
        }
        self.items = items
    }

    var providerName: String { provider == "codex" ? "Codex" : "Claude" }

    func item(_ id: String) -> Item? { items.first { $0.id == id } }

    static func changed(_ project: String, provider: String, to item: Item?) -> String {
        let name = provider == "codex" ? "Codex" : "Claude"
        guard let item else { return "New \(name) sessions in \(project) let the proxy pick an account." }
        return "New \(name) sessions in \(project) start on \(item.name)."
    }
}

@MainActor @Observable
final class SessionAccountLoad {
    private var session: String?
    private var reading: SessionAccountReading?
    private(set) var revision = 0

    func current(_ sessionID: String) -> SessionAccountReading? { session == sessionID ? reading : nil }

    func key(_ sessionID: String) -> String { sessionID + "#\(revision)" }

    func changed() { revision += 1 }

    func load(_ sessionID: String, read: () async throws -> SessionAccountReading) async {
        guard let fresh = try? await read() else { return }
        session = sessionID
        reading = fresh
    }
}
