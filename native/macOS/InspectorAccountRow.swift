import SwiftUI

struct InspectorAccountRow: View {
    var model: AgenthailModel
    let session: SessionState
    let canControl: Bool
    let load: SessionAccountLoad
    @State private var pending = false

    private var current: SessionAccountReading? { load.current(session.id) }

    var body: some View {
        if let setting = current?.account {
            let menu = SessionAccountMenu(setting)
            GridRow {
                Text("Account").foregroundStyle(DesktopPalette.text2)
                Menu {
                    Picker("Account", selection: Binding(get: { menu.selected }, set: { choose($0) })) {
                        ForEach(menu.items) { item in Text(item.title).tag(item.id) }
                    }
                    .pickerStyle(.inline)
                    .labelsHidden()
                    if let note = menu.note {
                        Divider()
                        Text(note)
                    }
                } label: {
                    HStack(spacing: 3) {
                        Text(menu.value).lineLimit(1).truncationMode(.middle)
                        Image(systemName: "chevron.up.chevron.down")
                            .font(.system(size: DesktopType.caption - 2, weight: .semibold))
                    }
                    .foregroundStyle(disabled ? DesktopPalette.text2 : DesktopPalette.accentText)
                    .contentShape(Rectangle())
                }
                .menuStyle(.button)
                .buttonStyle(.plain)
                .menuIndicator(.hidden)
                .fixedSize()
                .disabled(disabled)
                .accessibilityLabel("Account, \(menu.value)")
                .accessibilityIdentifier("session-account")
                .help(help(setting, note: menu.note))
            }
        } else if let configRoot = session.claudeConfigRoot {
            GridRow {
                Text("Account").foregroundStyle(DesktopPalette.text2)
                Text(configRoot.signedInAs.flatMap { $0.isEmpty ? nil : $0 } ?? configRoot.name)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .font(.system(size: DesktopType.body))
                    .textSelection(.enabled)
            }
            .help(configRoot.summary + "\n" + configRoot.root + (current?.why.map { "\n" + $0 } ?? ""))
        }
    }

    private var disabled: Bool { !canControl || pending }

    private func help(_ setting: SessionAccountSetting, note: String?) -> String {
        var lines = ["Through the \(setting.proxy) proxy"]
        if let note { lines.append(note) }
        if let root = session.claudeConfigRoot { lines.append(root.summary + "\n" + root.root) }
        return lines.joined(separator: "\n")
    }

    private func choose(_ id: String) {
        guard !pending else { return }
        pending = true
        Task {
            if await model.setSessionAccount(sessionID: session.id, account: id) { load.changed() }
            pending = false
        }
    }
}
