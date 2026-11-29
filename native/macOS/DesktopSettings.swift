import AppKit
import CoreImage.CIFilterBuiltins
import SwiftUI

struct DesktopSettings: View {
    var model: AgenthailModel
    var initialTab = 0
    @State private var tab: Int?
    @State private var devicesPage = 0

    var body: some View {
        TabView(selection: Binding(get: { tab ?? initialTab }, set: { tab = $0 })) {
            OverviewSettings(model: model) {
                devicesPage = 1
                tab = 3
            }
                .tabItem { Label("Overview", systemImage: "square.grid.2x2") }.tag(0)
            SettingsPages(pages: [
                ("General", AnyView(GeneralSettings(model: model))),
                ("Notifications", AnyView(NotificationSettings(model: model))),
                ("Keyboard", AnyView(KeyboardSettings())),
            ])
                .tabItem { Label("General", systemImage: "gearshape") }.tag(1)
            AppearanceSettings(model: model)
                .tabItem { Label("Appearance", systemImage: "paintpalette") }.tag(2)
            SettingsPages(pages: [
                ("Devices", AnyView(DevicesSettings(model: model))),
                ("Browser Sign-in", AnyView(SigninSettings(model: model))),
            ], shown: $devicesPage)
                .tabItem { Label("Devices", systemImage: "iphone") }.tag(3)
            SettingsPages(pages: [
                ("Waiting and handoffs", AnyView(DeliverySettings(model: model))),
                ("Activity", AnyView(ActivitySettings(model: model))),
            ])
                .tabItem { Label("Delivery", systemImage: "arrow.triangle.branch") }.tag(4)
            ClaudeCompactSettings(model: model)
                .tabItem { Label("Claude", systemImage: "rectangle.compress.vertical") }.tag(5)
            SettingsPages(pages: [
                ("On this Mac", AnyView(AgentSwitchSettings(model: model))),
                ("Roles", AnyView(AgentRolesSettings(model: model))),
                ("Assignments", AnyView(AgentAssignmentsSettings(model: model))),
            ])
                .tabItem { Label("Agents", systemImage: "person.2") }.tag(6)
        }
        .frame(width: 700, height: 520)
        .task { await model.loadOperations() }
    }
}

struct SettingsPages: View {
    let pages: [(title: String, view: AnyView)]
    var shown: Binding<Int>?
    @State private var own = 0

    var body: some View {
        let selection = shown ?? $own
        VStack(spacing: 0) {
            Picker("", selection: selection) {
                ForEach(pages.indices, id: \.self) { Text(pages[$0].title).tag($0) }
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            .fixedSize()
            .padding(.top, DesktopSpace.m)
            pages[min(max(selection.wrappedValue, 0), pages.count - 1)].view
        }
    }
}

struct SettingsError: View {
    var model: AgenthailModel

    var body: some View {
        if let error = model.operationError {
            Label(error, systemImage: "exclamationmark.triangle")
                .font(.system(size: DesktopType.secondary))
                .foregroundStyle(DesktopPalette.failed)
                .textSelection(.enabled)
        }
    }
}

struct GeneralSettings: View {
    var model: AgenthailModel
    @AppStorage(SpotlightIndex.preferenceKey) private var spotlightSessions = true
    @ObservedObject private var shortcuts = ShortcutStore.shared
    @State private var personName = ""
    @State private var showsConnectionDetails = false

    var body: some View {
        Form {
            Section("Connection") {
                LabeledContent("Agenthail") {
                    Text(connectionLabel)
                        .foregroundStyle(model.isConnected ? DesktopPalette.done : DesktopPalette.failed)
                }
                if let notice = model.daemonBuildNotice {
                    Text(notice)
                        .font(.system(size: DesktopType.secondary))
                        .foregroundStyle(DesktopPalette.failed)
                        .textSelection(.enabled)
                }
                DisclosureGroup("Details", isExpanded: $showsConnectionDetails) {
                    if let pid = model.daemon?.pid {
                        LabeledContent("Process", value: String(pid))
                    }
                    if let build = model.daemonBuild {
                        LabeledContent("Daemon build") {
                            Text(build.label).font(.system(size: DesktopType.secondary, design: .monospaced)).textSelection(.enabled)
                        }
                    }
                    if let listen = model.settings?.dashboard.listen {
                        LabeledContent("Local listener") {
                            Text(listen).font(.system(size: DesktopType.secondary, design: .monospaced)).textSelection(.enabled)
                        }
                    }
                }
                HStack {
                    Button("Restart Agenthail") { model.restartDaemon() }
                    Button("Login Item Settings…") { _ = NativeCommand.run(["service", "settings"]) }
                }
            }
            if let person = model.snapshot?.person {
                Section {
                    TextField("Your name", text: $personName, prompt: Text(person.name))
                        .onSubmit { savePersonName(person) }
                    HStack {
                        Button("Save") { savePersonName(person) }
                            .disabled(PersonNameDraft.submission(personName, current: person) == nil)
                        if person.set {
                            Button("Use This Account's Name") {
                                personName = ""
                                model.setPersonName("")
                            }
                        }
                    }
                } header: {
                    Text("Your name")
                } footer: {
                    Text(person.set ? "Agents on this computer see what you write in Agenthail as from \(person.name)." : "Agents on this computer see what you write in Agenthail as from \(person.name), this account's name, until you set yours.")
                        .font(.system(size: DesktopType.secondary))
                        .foregroundStyle(DesktopPalette.text2)
                }
                .onAppear { personName = PersonNameDraft.field(for: person) }
                .onChange(of: person) { _, current in personName = PersonNameDraft.field(for: current) }
            }
            Section("Composer") {
                DesktopTurnNoticeSetting()
            }
            Section("Sending while an agent works") {
                Picker(shortcuts.label(.send) ?? "Send", selection: Binding(get: { model.busyDelivery }, set: { model.setBusyDelivery($0) })) {
                    Text("Queue the message (default)").tag(FollowUpAction.queue)
                    Text("Steer the running turn").tag(FollowUpAction.steer)
                }
                .pickerStyle(.radioGroup)
                .disabled(!model.hasSnapshot)
                Text("\(shortcuts.label(.sendAlternate).map { "\($0) always does" } ?? "Send the other way does") the other one. Agents that can't be steered mid-turn send queued messages after the turn. This setting is shared with your iPhone and other Agenthail apps.")
                    .font(.system(size: DesktopType.secondary))
                    .foregroundStyle(DesktopPalette.text2)
            }
            Section {
                let hours = model.codexRecentHours
                Picker("Codex recent window", selection: Binding(get: { hours }, set: { model.setCodexRecentHours($0) })) {
                    ForEach(CodexRecentWindow.choices(including: hours), id: \.self) { Text(CodexRecentWindow.label($0)).tag($0) }
                }
                .disabled(!model.hasSnapshot)
            } header: {
                Text("Current work")
            } footer: {
                Text("Codex threads stay in Recent this long after their last activity.")
                    .font(.system(size: DesktopType.secondary))
                    .foregroundStyle(DesktopPalette.text2)
            }
            Section {
                Toggle("Resume sessions after a usage limit resets", isOn: Binding(get: { model.resumesAfterLimit }, set: { model.setResumeAfterLimit($0) }))
                    .disabled(model.settings == nil)
                Toggle("Move stopped sessions to a proxy with room", isOn: Binding(get: { model.movesAfterLimit }, set: { model.setMoveAfterLimit($0) }))
                    .disabled(model.settings == nil || !model.resumesAfterLimit)
            } footer: {
                Text("A Claude session a usage limit stopped is sent its queued messages once the limit resets, or asked to continue when it has none. Turned off, queued messages still wait for the reset. A session Agenthail runs can instead move to a Claude account proxy that has room and resume there.")
                    .font(.system(size: DesktopType.secondary))
                    .foregroundStyle(DesktopPalette.text2)
            }
            if let roots = model.settings?.claudeRoots, roots.count > 1 {
                Section {
                    Picker("Claude root for sessions you start", selection: Binding(get: { model.claudeDefaultRoot }, set: { model.setClaudeDefaultRoot($0) })) {
                        Text("The primary root").tag("")
                        ForEach(roots, id: \.self) { Text($0).tag($0) }
                    }
                } footer: {
                    Text("A session an agent starts stays in the agent's root, and a replacement lead in the old lead's root. Sessions never move to another root on their own.")
                        .font(.system(size: DesktopType.secondary))
                        .foregroundStyle(DesktopPalette.text2)
                }
            }
            if let remoteControl = model.claudeRemoteControl, remoteControl.available, !remoteControl.roots.isEmpty {
                Section {
                    ForEach(remoteControl.roots) { root in
                        LabeledContent {
                            if let problem = root.problem {
                                Text(problem).foregroundStyle(DesktopPalette.failed).textSelection(.enabled)
                            } else {
                                Toggle("", isOn: Binding(get: { root.atStartup == true }, set: { model.setClaudeRemoteControl(root: root.root, atStartup: $0) }))
                                    .labelsHidden()
                                    .toggleStyle(.switch)
                            }
                        } label: {
                            Text(root.name)
                            if root.problem == nil, root.atStartup == nil {
                                Text("Not set; Claude's default applies")
                            }
                        }
                    }
                } header: {
                    Text("Claude Remote Control at startup")
                } footer: {
                    Text("New Claude sessions on an account with this on start Remote Control, so what you write here reaches them as your own turn. Sessions already running keep what they started with.")
                        .font(.system(size: DesktopType.secondary))
                        .foregroundStyle(DesktopPalette.text2)
                }
            }
            Section("Spotlight") {
                Toggle("Show sessions in Spotlight", isOn: $spotlightSessions)
                Text("Spotlight on this Mac can find sessions by name and folder. Choosing one opens it here.")
                    .font(.system(size: DesktopType.secondary))
                    .foregroundStyle(DesktopPalette.text2)
            }
            SettingsError(model: model)
        }
        .formStyle(.grouped)
    }

    private func savePersonName(_ person: PersonState) {
        if let name = PersonNameDraft.submission(personName, current: person) { model.setPersonName(name) }
    }

    private var connectionLabel: String {
        if model.isConnected { return "Connected" }
        if model.daemonSlow { return "Slow to respond" }
        return model.connectionError ?? "Not running"
    }
}

struct DevicesSettings: View {
    var model: AgenthailModel
    @State private var revoking: DeviceState?

    var body: some View {
        Form {
            Section {
                LabeledContent("Phone access") {
                    if let remote = model.settings?.remoteAccess {
                        Toggle("", isOn: Binding(get: { remote.enabled }, set: { model.setRemoteAccess($0) }))
                            .labelsHidden()
                            .toggleStyle(.switch)
                    } else {
                        ProgressView().controlSize(.small)
                    }
                }
                if let remote = model.settings?.remoteAccess {
                    Text(remote.enabled ? "Reachable privately through Tailscale\(remote.dnsName.map { " at \($0)" } ?? "")." : remote.error ?? "Your iPhone can reach this Mac only while phone access is on.")
                        .font(.system(size: DesktopType.secondary))
                        .foregroundStyle(remote.error == nil ? DesktopPalette.text2 : DesktopPalette.failed)
                }
            }
            if let remote = model.settings?.remoteAccess {
                BrowserAccessSection(remote: remote, createLink: model.createLoginLink)
            }
            Section("Pair an iPhone") {
                if let pairing = model.pairing {
                    PairingCode(pairing: pairing, cancel: { model.cancelPairing(id: pairing.id) })
                } else {
                    Button("Show Pairing Code") { model.createPairing() }
                        .disabled(model.settings?.remoteAccess.enabled != true)
                }
                if let notice = model.pairingNotice {
                    Text(notice)
                        .font(.system(size: DesktopType.secondary))
                        .foregroundStyle(DesktopPalette.text2)
                }
            }
            Section("Paired devices") {
                if model.devices.isEmpty {
                    Text("No devices are paired.").foregroundStyle(DesktopPalette.text2)
                }
                ForEach(model.devices) { device in
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(device.name)
                            Text([device.pushEnabled ? "Notifications on" : "Notifications off", device.lastSeenAt.map { "seen \(relativeAge($0))" }].compactMap { $0 }.joined(separator: " · "))
                                .font(.system(size: DesktopType.secondary))
                                .foregroundStyle(DesktopPalette.text2)
                        }
                        Spacer()
                        Button("Revoke", role: .destructive) { revoking = device }
                    }
                }
            }
            .confirmationDialog(revoking.map { "Disconnect \($0.name) from this computer?" } ?? "", isPresented: Binding(get: { revoking != nil }, set: { if !$0 { revoking = nil } }), presenting: revoking) { device in
                Button("Disconnect", role: .destructive) { model.revokeDevice(device.id) }
            } message: { _ in
                Text("It stops reaching this computer until you pair it again.")
            }
            if let daemon = model.daemon {
                HostsSection(daemon: daemon)
            }
            SettingsError(model: model)
        }
        .formStyle(.grouped)
    }
}

private struct HostsSection: View {
    let daemon: DaemonState

    var body: some View {
        Section("Hosts") {
            if let host = daemon.host {
                LabeledContent("This Mac", value: host.name)
            }
            if (daemon.hosts ?? []).isEmpty {
                Text("No other hosts are paired. Run agenthail hosts invite on the other host, then agenthail hosts add here.")
                    .font(.system(size: DesktopType.secondary))
                    .foregroundStyle(DesktopPalette.text2)
                    .textSelection(.enabled)
            }
            ForEach(daemon.hosts ?? []) { host in
                VStack(alignment: .leading, spacing: 2) {
                    HStack {
                        Text(host.name)
                        Spacer()
                        Text(host.stateLabel)
                            .foregroundStyle(host.isHealthy ? DesktopPalette.done : DesktopPalette.failed)
                    }
                    if let detail = host.detail, !detail.isEmpty {
                        Text(detail)
                            .font(.system(size: DesktopType.secondary))
                            .foregroundStyle(DesktopPalette.text2)
                            .textSelection(.enabled)
                    }
                    if let build = host.build {
                        Text(build.label)
                            .font(.system(size: DesktopType.secondary, design: .monospaced))
                            .foregroundStyle(DesktopPalette.text2)
                            .textSelection(.enabled)
                    }
                    if let notice = host.notice, !notice.isEmpty {
                        Text(notice)
                            .font(.system(size: DesktopType.secondary))
                            .foregroundStyle(DesktopPalette.failed)
                            .textSelection(.enabled)
                    }
                }
                .accessibilityElement(children: .combine)
            }
        }
    }
}

private struct PairingCode: View {
    let pairing: PairingResponse
    let cancel: () -> Void

    var body: some View {
        HStack(alignment: .top, spacing: 14) {
            if let image = QRCodeImage.make(pairing.pairingURL) {
                Image(nsImage: image).interpolation(.none).resizable().frame(width: 128, height: 128)
            }
            VStack(alignment: .leading, spacing: 6) {
                Text("Waiting for the iPhone")
                Text("Scan with the iPhone's camera, or with Scan pairing code in Agenthail. \(PairingProgress.deadline(pairing))")
                    .font(.system(size: DesktopType.secondary))
                    .foregroundStyle(DesktopPalette.text2)
                Text(pairing.endpoint)
                    .font(.system(size: DesktopType.caption, design: .monospaced))
                    .textSelection(.enabled)
                    .lineLimit(2)
                Button("Cancel", action: cancel)
            }
        }
        .onDisappear(perform: cancel)
    }

}

enum QRCodeImage {
    static func make(_ value: String) -> NSImage? {
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(value.utf8)
        filter.correctionLevel = "M"
        guard let output = filter.outputImage?.transformed(by: CGAffineTransform(scaleX: 8, y: 8)) else { return nil }
        let representation = NSCIImageRep(ciImage: output)
        let image = NSImage(size: representation.size)
        image.addRepresentation(representation)
        return image
    }
}

struct NotificationSettings: View {
    var model: AgenthailModel

    var body: some View {
        Form {
            Section {
                let status = model.settings?.notifications
                LabeledContent("Desktop notifications") {
                    if let status {
                        Toggle("", isOn: Binding(get: { status.enabled }, set: { model.updateNotifications($0 ? "notifications-enable" : "notifications-disable") }))
                            .labelsHidden()
                            .toggleStyle(.switch)
                    } else {
                        ProgressView().controlSize(.small)
                    }
                }
                Text(detail(status))
                    .font(.system(size: DesktopType.secondary))
                    .foregroundStyle(status?.error == nil ? DesktopPalette.text2 : DesktopPalette.failed)
                HStack {
                    Button("Send Test Notification") { model.updateNotifications("notifications-test") }
                        .disabled(status?.enabled != true)
                    if status?.authorization == "denied" {
                        Button("Open System Settings…") { model.updateNotifications("notifications-settings") }
                    }
                }
            } footer: {
                Text("Agenthail notifies when an agent finishes or fails, and when a message can't be delivered.")
                    .font(.system(size: DesktopType.secondary))
                    .foregroundStyle(DesktopPalette.text2)
            }
            if !model.notificationPreferences.isEmpty {
                Section("What notifies") {
                    ForEach(model.notificationPreferences) { preference in
                        Toggle(isOn: Binding(get: { preference.value }, set: { model.setNotificationPreference(preference.id, to: $0) })) {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(preference.title)
                                Text(preference.detail)
                                    .font(.system(size: DesktopType.secondary))
                                    .foregroundStyle(DesktopPalette.text2)
                            }
                        }
                        .toggleStyle(.switch)
                        .accessibilityIdentifier("notification-preference-\(preference.id)")
                    }
                }
            }
            SettingsError(model: model)
        }
        .formStyle(.grouped)
    }

    private func detail(_ status: NotificationStatusState?) -> String {
        guard let status else { return "Checking notification access…" }
        if let error = status.error, !error.isEmpty { return error }
        if status.authorization == "denied" { return "Blocked in System Settings." }
        return status.enabled ? "On. Alerts appear in Notification Center." : "Off."
    }
}

struct DeliverySettings: View {
    var model: AgenthailModel
    @State private var relayFrom = ""
    @State private var relayTo = ""
    @State private var relayPattern = ".*"
    @State private var relayOnce = false
    @State private var relayHandoff = "turn_finished"
    @State private var channelName = ""
    @State private var selectedChannel = ""
    @State private var channelTarget = ""
    @State private var channelMessage = ""


    var body: some View {
        Form {
            Section("Waiting to go out · \(model.queue.count)") {
                if model.queue.isEmpty {
                    Text("Nothing is waiting to be delivered.").foregroundStyle(DesktopPalette.text2)
                }
                ForEach(model.queue) { QueueItemRow(model: model, item: $0) }
            }
            RecentOutcomesSection(history: model.history)
            Section {
                if (model.snapshot?.relays ?? []).isEmpty {
                    Text("No automatic handoffs yet.").foregroundStyle(DesktopPalette.text2)
                }
                ForEach(model.snapshot?.relays ?? []) { relay in
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("\(relay.from) → \(relay.to)")
                            Text(relay.pattern)
                                .font(.system(size: DesktopType.caption, design: .monospaced))
                                .foregroundStyle(DesktopPalette.text2)
                                .lineLimit(1)
                            Text(RelayFacts.state(relay))
                                .font(.system(size: DesktopType.caption))
                                .foregroundStyle(DesktopPalette.text2)
                            if let error = relay.lastError, !error.isEmpty {
                                Text(error).font(.system(size: DesktopType.caption)).foregroundStyle(DesktopPalette.text2)
                            }
                        }
                        Spacer()
                        Button("Remove") { model.performOperation(action: "relay-remove", relayID: relay.id) }
                    }
                }
                SessionPickerField(title: "When", selection: $relayFrom, model: model)
                Picker("hand off when", selection: $relayHandoff) {
                    Text("Turn finished").tag("turn_finished")
                    Text("Goal completed").tag("goal_completed")
                }
                TextField("finishes with text matching", text: $relayPattern)
                SessionPickerField(title: "Hand off to", selection: $relayTo, model: model, writableOnly: true)
                Toggle("Run this handoff once", isOn: $relayOnce)
                Button("Add Handoff") {
                    model.performOperation(action: "relay-add", fromID: relayFrom, toID: relayTo, pattern: relayPattern, once: relayOnce, handoff: relayHandoff)
                }
                .disabled(relayFrom.isEmpty || relayTo.isEmpty)
            } header: {
                Text("Automatic handoffs · \(model.snapshot?.relays.count ?? 0)")
            } footer: {
                Text("When one session finishes with matching text, Agenthail sends its reply to another.")
                    .font(.system(size: DesktopType.secondary))
                    .foregroundStyle(DesktopPalette.text2)
            }
            Section("Channels") {
                if (model.snapshot?.channels ?? []).isEmpty {
                    Text("No shared channels yet.").foregroundStyle(DesktopPalette.text2)
                }
                HStack {
                    TextField("New channel", text: $channelName)
                    Button("Create") {
                        model.performOperation(action: "channel-create", channel: channelName)
                        selectedChannel = channelName
                        channelName = ""
                    }
                    .disabled(channelName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
                Picker("Channel", selection: $selectedChannel) {
                    Text("Choose a channel").tag("")
                    ForEach(model.snapshot?.channels ?? []) { Text("#\($0.name)").tag($0.name) }
                }
                if let channel = model.snapshot?.channels.first(where: { $0.name == selectedChannel }) {
                    ForEach(channel.memberDetails ?? []) { member in
                        HStack {
                            Text(member.display).lineLimit(1)
                            Spacer()
                            Button("Remove") { model.performOperation(action: "channel-remove", channel: channel.name, targetID: member.id) }
                        }
                    }
                    if channel.memberDetails == nil && !channel.members.isEmpty {
                        Text(channel.members.joined(separator: ", ")).foregroundStyle(DesktopPalette.text2)
                    }
                    HStack {
                        SessionPickerField(title: "Add", selection: $channelTarget, model: model, writableOnly: true)
                        Button("Add") { model.performOperation(action: "channel-add", channel: selectedChannel, targetID: channelTarget) }
                            .disabled(channelTarget.isEmpty)
                    }
                    TextField("Message everyone in #\(channel.name)", text: $channelMessage, axis: .vertical)
                        .lineLimit(2...5)
                    HStack {
                        Button("Delete Channel", role: .destructive) { model.performOperation(action: "channel-delete", channel: selectedChannel) }
                        Spacer()
                        Button("Send") {
                            model.performOperation(action: "channel-send", message: channelMessage, channel: selectedChannel, author: "person")
                            channelMessage = ""
                        }
                        .disabled(channelMessage.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    }
                }
            }
            SettingsError(model: model)
        }
        .formStyle(.grouped)
    }
}

struct ActivitySettings: View {
    @Bindable var model: AgenthailModel
    @State private var searching: Task<Void, Never>?

    private func search(after delay: Duration) {
        searching?.cancel()
        searching = Task {
            try? await Task.sleep(for: delay)
            guard !Task.isCancelled else { return }
            await model.loadAudit(reset: true)
        }
    }

    var body: some View {
        Form {
            Section {
                HStack {
                    TextField("Search activity", text: $model.auditQuery)
                        .onSubmit { search(after: .zero) }
                        .onChange(of: model.auditQuery) { search(after: .milliseconds(250)) }
                    Picker("", selection: $model.auditKind) {
                        Text("All events").tag("")
                        ForEach(model.auditKinds, id: \.self) { Text(AuditFacts.kindLabel($0)).tag($0) }
                    }
                    .labelsHidden()
                    .frame(maxWidth: 170)
                    .onChange(of: model.auditKind) { search(after: .zero) }
                }
            }
            Section("Recent activity · \(SettingsCounts.history(model.history.count))") {
                if model.audit.isEmpty {
                    Text("No activity matches these filters.").foregroundStyle(DesktopPalette.text2)
                }
                ForEach(model.audit) { AuditEventRow(entry: $0) }
                if model.auditHasMore {
                    Button("Load More") { Task { await model.loadAudit(reset: false) } }
                }
            }
            SettingsError(model: model)
        }
        .formStyle(.grouped)
        .onAppear { model.operationsVisible = true }
        .onDisappear { model.operationsVisible = false }
    }
}
