import SwiftUI

struct IOSSessionAccountRow: View {
    var model: AgenthailIOSModel
    let sessionID: String
    let load: SessionAccountLoad

    var body: some View {
        if let setting = load.current(sessionID)?.account {
            let menu = SessionAccountMenu(setting)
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
                LabeledContent("Account", value: menu.value)
            }
            .accessibilityLabel("Account, \(menu.value)")
            .accessibilityHint("Through the \(setting.proxy) proxy" + (menu.note.map { ". " + $0 } ?? ""))
            .accessibilityIdentifier("session-account")
            .disabled(model.pendingControls.contains(sessionID))
        }
    }

    private func choose(_ id: String) {
        Task {
            if await model.setSessionAccount(sessionID, account: id) { load.changed() }
        }
    }
}
