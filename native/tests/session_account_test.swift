@testable import AgenthailHelpers
import Foundation

@main
struct SessionAccountTest {
    static func main() {
        let options = #""options":[{"account":"claude-team.json","label":"team@example.com","room":true},{"account":"claude-spare.json","label":"","room":false}]"#
        let project = #""project":{"account":"claude-team.json","label":"team@example.com","prefix":"team","source":"project"}"#

        let following = reading(#"{"account":{"provider":"claude","proxy":"office","current":{"account":"claude-team.json","label":"team@example.com","prefix":"team","source":"project"},\#(project),\#(options)}}"#)
        let menu = SessionAccountMenu(following.account!)
        expect(menu.items.map(\.id) == ["", "auto", "claude-team.json", "claude-spare.json"], "the picker offers the project default, Automatic, then each account: \(menu.items)")
        expect(menu.items[0].title == "Project default (team@example.com)", "the project default names its account: \(menu.items[0].title)")
        expect(menu.items[2].title == "team@example.com · has room" && menu.items[3].title == "claude-spare.json · no room", "each account shows its room, by its id when it has no label: \(menu.items)")
        expect(menu.selected == "" && menu.value == "team@example.com (project)", "a session on its project's default says so: \(menu.value)")

        let pinned = SessionAccountMenu(reading(#"{"account":{"provider":"claude","proxy":"office","current":{"account":"claude-spare.json","label":"spare@example.com","prefix":"spare","source":"session"},\#(options)}}"#).account!)
        expect(pinned.selected == "claude-spare.json" && pinned.value == "spare@example.com (this session)", "a session's own pin says so: \(pinned.value)")
        expect(pinned.items[0].title == "Project default (Automatic)", "a project without a default follows the proxy's pick")

        let automatic = SessionAccountMenu(reading(#"{"account":{"provider":"codex","proxy":"office","current":{"source":"session"},"options":[]}}"#).account!)
        expect(automatic.selected == "auto" && automatic.value == "Automatic (this session)", "a session pinned to Automatic says so: \(automatic.value)")

        let unset = SessionAccountMenu(reading(#"{"account":{"provider":"claude","proxy":"office","current":{},"options":null}}"#).account!)
        expect(unset.selected == "" && unset.value == "Automatic" && unset.items.count == 2, "a session with no pin anywhere is Automatic, following its project")

        let gone = SessionAccountMenu(reading(#"{"account":{"provider":"claude","proxy":"office","current":{"account":"claude-old.json","label":"old@example.com","prefix":"old","source":"session"},"options":[]}}"#).account!)
        expect(gone.selected == "claude-old.json" && gone.items.last?.title == "old@example.com", "a pin the proxy no longer lists stays shown and picked")

        expect(following.account.map(SessionAccountMenu.init)?.note == nil, "a proxy that answered adds no note")
        let keyless = SessionAccountMenu(reading(#"{"account":{"provider":"claude","proxy":"shared","current":{},"options":[],"optionsProblem":{"problem":"key_missing","message":"No management key for the shared proxy on this host.","fix":"Add one with `agenthail proxies key shared --key-file <path>`."}}}"#).account!)
        expect(keyless.note == "No management key for the shared proxy on this host. Add one with agenthail proxies key shared --key-file <path>.", "a proxy with no key says why the menu lists no accounts: \(keyless.note ?? "nil")")

        let direct = reading(#"{"account":null,"unavailable":{"account":"the session's root signs in directly"}}"#)
        expect(direct.account == nil && direct.why == "the session's root signs in directly", "a session without a proxy says why")

        let report = try! JSONDecoder().decode(UsageReport.self, from: Data(#"""
        {"sets":[{"host":"laptop","hostId":"h1","local":true,"provider":"proxy","name":"office","accounts":[
          {"id":"claude-team.json","provider":"claude","label":"team@example.com","status":"active","room":true},
          {"id":"claude-spare.json","provider":"claude","label":"spare@example.com","status":"active","room":false},
          {"id":"claude-older.json","provider":"claude","label":"older@example.com","status":"active"},
          {"id":"claude-off.json","provider":"claude","label":"off@example.com","status":"disabled"},
          {"id":"codex-main.json","provider":"codex","label":"main@example.com","status":"active"}]},
         {"host":"server","hostId":"h2","local":false,"provider":"proxy","name":"remote","accounts":[{"id":"claude-far.json","provider":"claude","label":"far@example.com","status":"active"}]}]}
        """#.utf8))
        let claude = ProjectAccountChoices(provider: "claude", report: report, pin: nil)
        expect(claude.items.map(\.account) == ["claude-team.json", "claude-spare.json", "claude-older.json"], "a project offers this computer's enabled accounts of the provider: \(claude.items)")
        expect(claude.items.map(\.title) == ["team@example.com · has room", "spare@example.com · no room", "older@example.com"] && claude.selected == ProjectAccountChoices.automatic, "with no default the project is Automatic: \(claude.items)")
        expect(claude.items[0].proxy == "office", "an account names the proxy it is set through")

        let codex = ProjectAccountChoices(provider: "codex", report: report, pin: ProjectAccountPin(proxy: "office", account: "codex-main.json", prefix: "main", label: "main@example.com"))
        expect(codex.selected == codex.items.first?.id && codex.items.count == 1, "a project's default is picked")

        let unreported = ProjectAccountChoices(provider: "claude", report: nil, pin: ProjectAccountPin(proxy: "office", account: "claude-team.json", prefix: "team", label: "team@example.com"))
        expect(unreported.items.count == 1 && unreported.selected == unreported.items[0].id, "a default stays shown when the proxy has not answered")

        expect(ProjectAccountChoices.changed("web", provider: "claude", to: claude.items[0]) == "New Claude sessions in web start on team@example.com.", "the notice names the account")
        expect(ProjectAccountChoices.changed("web", provider: "codex", to: nil) == "New Codex sessions in web let the proxy pick an account.", "clearing says the proxy picks")

        let snapshot = try! JSONDecoder().decode(ProjectState.self, from: Data(#"{"id":"repo:web","displayName":"web","checkouts":[],"accounts":{"claude":{"provider":"claude","proxy":"office","account":"claude-team.json","prefix":"team","label":"team@example.com"}}}"#.utf8))
        expect(snapshot.accounts?["claude"]?.name == "team@example.com", "a project row carries its account defaults")
        print("session account tests passed")
    }

    static func reading(_ json: String) -> SessionAccountReading {
        try! JSONDecoder().decode(SessionAccountReading.self, from: Data(json.utf8))
    }

    static func expect(_ condition: Bool, _ message: String) {
        if !condition {
            FileHandle.standardError.write(Data("FAIL session_account_test: \(message)\n".utf8))
            exit(1)
        }
    }
}
