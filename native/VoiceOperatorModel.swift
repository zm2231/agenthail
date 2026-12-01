import Foundation
import SwiftUI

@MainActor
final class VoiceOperatorModel: ObservableObject {
    @Published var state: VoiceState?
    @Published var detail: SessionDetail?
    @Published var error: String?
    @Published var activityError: String?
    @Published var ready = false
    @Published var working = false
    @Published var dialing = false
    @Published var connectionError: String?
    @Published var muted = false
    @Published private(set) var microphoneDenied = false
    @Published var audioConnected = false
    @Published private(set) var hostHangupPending = false
    @Published private(set) var hostHangupUnconfirmed = false
    @Published var text = ""
    @Published var targetID = ""
    let isPreview: Bool
    let audio: any VoiceAudioClient
    let diagnostics: VoiceCallDiagnostics?
    private var api: (any VoiceServiceClient)?
    private var timelineAPI: AgenthailAPI?
    private var polling: Task<Void, Never>?
    private var heartbeat: Task<Void, Never>?
    var heartbeatInterval: Duration = .seconds(10)
    var heartbeatGrace: Duration = .seconds(30)
    private var activityRefresh: Task<Void, Never>?
    private var mediaRecovery: Task<Void, Never>?
    private var visibleScreens: Int?
    private var generation = 0
    private var attemptID: String?
    private var appliedSDP: String?
    private var channelOpen = false
    private var connectedReported = false
    private var startSubmitted = false
    // The host refuses voice-requested actions while the microphone is muted
    // or held, so the phone reports each change in order once the host has
    // the call.
    private var held = false
    private var hostHasCall = false
    private var reportedInputMuted = false
    private var inputRevision = 0
    private var hostHangupAttemptID: String?
    private var closed = false
    private var workID = 0
    var hasLocalCall: Bool { dialing || audioConnected || attemptID != nil }
    var committedRoute: String { state?.target?.name ?? "Agenthail orchestrator" }
    // Why Call is unavailable, shown in Voice details so a disabled button
    // can be explained.
    var callUnavailableReason: String? {
        if closed { return "This screen is closed." }
        if !ready { return "Call audio is not ready." }
        if working { return "Another voice action is in progress." }
        if dialing { return "A call is starting." }
        if audioConnected { return "A call is connected." }
        if hostHangupPending { return "The host has not yet confirmed the last hangup." }
        if hostHangupUnconfirmed { return "The host did not confirm the last hangup." }
        if state?.hasCall == true { return "The host still has a call." }
        if state?.phase == "blocked" { return "The host blocked voice calls." }
        if let connectionError { return connectionError }
        return nil
    }
    var canCall: Bool { callUnavailableReason == nil }
    var canStartNewConversation: Bool {
        state != nil && !working && !dialing && !audioConnected && !hostHangupPending && !hostHangupUnconfirmed
            && !closed && state?.hasCall != true && state?.occupied != true
            && state?.phase != "creating" && state?.phase != "blocked"
    }

    init(preview: Bool = false, targetID: String = "", api: (any VoiceServiceClient)? = nil, timelineAPI: AgenthailAPI? = nil, audio: (any VoiceAudioClient)? = nil, diagnostics: VoiceCallDiagnostics? = nil, unavailable: String? = nil) {
        isPreview = preview
        self.targetID = targetID
        self.diagnostics = diagnostics
#if os(iOS)
        self.audio = audio ?? NativeVoiceAudio()
#else
        self.audio = audio ?? VoiceAudioBridge()
#endif
#if DEBUG
        if preview {
            state = try? JSONDecoder().decode(VoiceState.self, from: Data(Self.previewState.utf8))
#if os(iOS)
            detail = try? JSONDecoder().decode(SessionDetail.self, from: Data(SessionPreview.previewDetailJSON.utf8))
#endif
            ready = true
            if ProcessInfo.processInfo.arguments.contains("--preview-voice-live") { attemptID = "preview-call" }
            return
        }
#endif
        self.api = api
        self.timelineAPI = timelineAPI
        error = unavailable
        self.audio.onMessage = { [weak self] type, value in self?.receive(type, value) }
    }

    convenience init(endpoint: URL, token: String, targetID: String = "", diagnostics: VoiceCallDiagnostics? = nil) {
        let api: VoiceAPI?
        var failure: String?
        do { api = try VoiceAPI(endpoint: endpoint, token: token) }
        catch { api = nil; failure = error.localizedDescription }
        self.init(targetID: targetID, api: api, timelineAPI: api == nil ? nil : AgenthailAPI(baseURL: endpoint, token: token), diagnostics: diagnostics, unavailable: failure)
    }

#if DEBUG
    private static var previewState: String {
        var events: [[String: Any]] = []
        for sequence in 1...10 {
            events.append([
                "sequence": sequence,
                "method": "thread/realtime/transcript/done",
                "params": ["role": sequence.isMultiple(of: 2) ? "assistant" : "user",
                           "text": sequence == 10 ? "Newest voice update" : "Conversation update \(sequence). This keeps enough history on screen to exercise follow-latest behavior."],
            ])
        }
        let value: [String: Any] = ["protocol": 1, "phase": "ready", "events": events, "truncated": false, "occupied": false]
        return String(data: try! JSONSerialization.data(withJSONObject: value), encoding: .utf8)!
    }
#endif

    func open() {
        guard let api, polling == nil, !closed else { return }
        audio.load(api.request(path: "api/v1/voice/peer"))
        polling = Task { [weak self] in
            while !Task.isCancelled {
                guard let self else { return }
                await self.refresh()
                try? await Task.sleep(for: .seconds(self.audioConnected ? 3 : 1))
            }
        }
    }

    func refresh() async {
        guard let api, !closed else { return }
        let current = generation
        do {
            let next = try await api.state()
            guard !closed, current == generation else { return }
            if next.phase == "unknown", hasLocalCall, let attemptID, next.attemptId == attemptID {
                state = next
                diagnostics?.end("host_unknown", id: attemptID)
                error = error ?? next.message ?? "The host can no longer confirm this call. Audio has stopped."
                hangup()
                return
            }
            if next.phase == "stopping", hasLocalCall, let attemptID, next.attemptId == attemptID {
                hostStopped(next, attempt: attemptID)
                return
            }
            let terminal = next.phase == "ended" || next.phase == "blocked"
            if terminal, (hostHangupPending || hostHangupUnconfirmed), next.attemptId != hostHangupAttemptID { return }
            if terminal, dialing || audioConnected {
                guard let attemptID, next.attemptId == attemptID else { return }
                diagnostics?.end(next.phase == "ended" ? "host_closed" : "host_blocked", id: attemptID)
                if error == nil {
                    let fallback: String
                    if next.phase == "blocked" { fallback = "The host blocked this voice call. Check Voice details before trying again." }
                    else if dialing { fallback = "The host ended this voice call before audio connected. Check Voice details before trying again." }
                    else { fallback = "The host ended this connected voice call. Check Voice details before trying again." }
                    error = next.message.flatMap { $0.isEmpty ? nil : $0 } ?? fallback
                }
            }
            state = next
            connectionError = nil
            if terminal {
                let hadLocalCall = dialing || audioConnected || attemptID != nil
                audioConnected = false; dialing = false; attemptID = nil
                if hadLocalCall { audio.end() }
                heartbeat?.cancel(); heartbeat = nil
                mediaRecovery?.cancel(); mediaRecovery = nil
                hostHangupPending = false
                hostHangupUnconfirmed = false
                hostHangupAttemptID = nil
                stopPollingIfIdle()
            }
            if let sdp = next.sdp, sdp != appliedSDP, let attemptID, next.attemptId == attemptID {
                appliedSDP = sdp
                try await audio.answer(sdp)
                if current == generation { diagnostics?.mark("sdp_applied", id: attemptID) }
            }
            refreshActivity(sessionID: next.session?.id, generation: current)
        } catch {
            guard !closed, current == generation else { return }
            connectionError = "Reconnecting: \(error.localizedDescription)"
        }
    }

    // A screen that tracks its visibility lets polling stop once no screen
    // shows the call and no call is active. Untracked models always poll.
    func screenAppeared() { visibleScreens = (visibleScreens ?? 0) + 1; open() }

    func screenDisappeared() {
        let visible = max(0, (visibleScreens ?? 1) - 1)
        visibleScreens = visible
        guard visible == 0 else { return }
        activityRefresh?.cancel(); activityRefresh = nil
        stopPollingIfIdle()
    }

    private func stopPollingIfIdle() {
        guard visibleScreens == 0, !hasLocalCall, !hostHangupPending, !hostHangupUnconfirmed else { return }
        polling?.cancel(); polling = nil
    }

    // Only new words follow the latest activity; call events such as a
    // heartbeat or mute change nothing on screen.
    var latestContentMarker: String {
        let transcript = state?.transcripts.last
        let item = detail?.timeline?.items.last
        return "\(transcript?.id ?? ""):\(transcript?.text ?? ""):\(item?.id ?? ""):\(item?.text ?? "")"
    }

    func activityAttachment(_ item: TimelineItem) async -> Data? {
        guard let timelineAPI, let id = detail?.session.id, let attachment = item.attachment else { return nil }
        let data = try? await timelineAPI.sessionAttachment(sessionID: id, id: attachment.id)
        guard !Task.isCancelled, !closed, detail?.session.id == id else { return nil }
        return data
    }

    // Timeline reads run beside the state poll, so a slow read never delays
    // applying the SDP answer or noticing the call's end.
    private func refreshActivity(sessionID: String?, generation current: Int) {
        guard visibleScreens != 0, activityRefresh == nil, let id = sessionID, let timelineAPI else { return }
        activityRefresh = Task { [weak self] in
            do {
                let next = try await timelineAPI.sessionDetail(id: id, includeTimeline: true, waitForCatchUp: true)
                guard let self else { return }
                self.activityRefresh = nil
                guard !Task.isCancelled, !self.closed, current == self.generation else { return }
                self.detail = next; self.activityError = nil
            } catch {
                guard let self else { return }
                self.activityRefresh = nil
                guard !Task.isCancelled, !self.closed, current == self.generation else { return }
                self.activityError = "Activity reconnecting: \(error.localizedDescription)"
            }
        }
    }

    // The heartbeat keeps the host's call alive. Once a call sends one, state
    // polling no longer renews it, so an open screen cannot hold a dead call.
    private func startHeartbeat(attempt: String, generation current: Int) {
        heartbeat?.cancel()
        heartbeat = Task { [weak self] in
            var lastSuccess = ContinuousClock.now
            while !Task.isCancelled {
                guard let self, !self.closed, current == self.generation,
                      self.attemptID == attempt, let api = self.api else { return }
                do {
                    let next = try await api.action(VoiceAction(action: "heartbeat", attemptId: attempt))
                    guard !Task.isCancelled, current == self.generation else { return }
                    lastSuccess = .now
                    if next.phase == "stopping", next.attemptId == attempt {
                        self.hostStopped(next, attempt: attempt)
                        return
                    }
                    if ["ended", "blocked", "unknown"].contains(next.phase) {
                        self.diagnostics?.end("host_\(next.phase)", id: attempt)
                        self.error = self.error ?? next.message ?? "The host ended this call."
                        self.hangup()
                        return
                    }
                } catch {
                    guard !Task.isCancelled, current == self.generation else { return }
                    if lastSuccess.duration(to: .now) >= self.heartbeatGrace {
                        self.diagnostics?.end("host_unreachable", id: attempt)
                        self.error = self.error ?? "The connection to Agenthail was lost. Audio has stopped; call again when it reconnects."
                        self.hangup()
                        return
                    }
                }
                do { try await Task.sleep(for: self.heartbeatInterval) } catch { return }
            }
        }
    }

    // Heartbeats would keep the host's stopping call alive forever.
    private func hostStopped(_ next: VoiceState, attempt: String) {
        state = next
        diagnostics?.end("host_stopping", id: attempt)
        error = error ?? next.message.flatMap { $0.isEmpty ? nil : $0 } ?? "The host ended this voice call."
        startSubmitted = false
        hangup()
    }

    func call() async {
        guard let api, canCall else { return }
        let work = beginWork(); dialing = true; error = nil; microphoneDenied = false; generation += 1
        let current = generation
        defer { endWork(work) }
        open()
        let callID = UUID()
        attemptID = callID.uuidString
        diagnostics?.begin(id: callID.uuidString)
        var stage = "target_select"
        do {
            let selected = try await api.action(VoiceAction(action: "select", targetId: targetID.trimmingCharacters(in: .whitespacesAndNewlines)))
            guard !closed, generation == current else { return }
            state = selected
            stage = "operator_prepare"
            let next = try await api.action(VoiceAction(action: "prepare"))
            guard !closed, generation == current else { return }
            state = next
            stage = "native_audio_start"
            appliedSDP = nil; channelOpen = false; connectedReported = false; startSubmitted = false; muted = false
            held = false; hostHasCall = false; reportedInputMuted = false; inputRevision = 0
            audio.configureCall(id: callID, name: committedRoute)
            try await audio.start()
        } catch {
            guard !closed, generation == current else { return }
            if !(error is CancellationError) { self.error = error.localizedDescription }
            microphoneDenied = error is VoiceMicrophoneDenied
            diagnostics?.failure(error, stage: stage, id: callID.uuidString)
            diagnostics?.end(microphoneDenied ? "microphone_denied" : "\(stage)_failed", id: callID.uuidString)
            dialing = false; attemptID = nil; audio.end()
        }
    }

    private func receive(_ type: String, _ value: String) {
        guard !closed else { return }
        switch type {
        case "loading": ready = false
        case "ready": ready = true
        case "unavailable": ready = false; error = value; hangup()
        case "offer":
            guard let api, let id = attemptID else { return }
            let current = generation
            diagnostics?.mark("offer_submitted", id: id)
            Task {
                guard !closed, generation == current else { return }
                startSubmitted = true
                do {
                    let next = try await api.action(VoiceAction(action: "start", attemptId: id, sdp: value))
                    if closed || generation != current {
                        _ = try? await api.action(VoiceAction(action: "stop", attemptId: id)); return
                    }
                    state = next
                    diagnostics?.mark("host_start_accepted", id: id)
                    hostHasCall = true
                    reportInput()
                    startHeartbeat(attempt: id, generation: current)
                } catch {
                    guard !closed, generation == current else {
                        _ = try? await api.action(VoiceAction(action: "stop", attemptId: id)); return
                    }
                    self.error = error.localizedDescription
                    diagnostics?.failure(error, stage: "host_start", id: id)
                    diagnostics?.end("host_start_rejected", id: id)
                    dialing = false
                    audio.end()
                    _ = try? await api.action(VoiceAction(action: "stop", attemptId: id))
                }
            }
        case "connection":
            audioConnected = value == "connected"
            if let attemptID { diagnostics?.mark("peer_\(value)", id: attemptID) }
            if value == "connected" { mediaRecovery?.cancel(); mediaRecovery = nil }
            // ICE reports disconnected during brief network changes and may
            // recover on its own; failed and closed are final.
            if value == "disconnected", mediaRecovery == nil {
                let current = generation
                mediaRecovery = Task { [weak self] in
                    do { try await Task.sleep(for: .seconds(10)) } catch { return }
                    guard let self, current == self.generation, !self.audioConnected else { return }
                    if let attemptID = self.attemptID { self.diagnostics?.end("peer_disconnected", id: attemptID) }
                    self.error = self.error ?? "Audio could not reconnect. Call again to resume this conversation."
                    self.hangup()
                }
            }
            if ["failed", "closed"].contains(value) {
                if let attemptID { diagnostics?.end("peer_\(value)", id: attemptID) }
                error = error ?? "Audio disconnected. Call again to resume this conversation."
                hangup()
            }
            reportConnected()
        case "channel":
            channelOpen = value == "open"
            if channelOpen, let attemptID { diagnostics?.mark("data_channel_open", id: attemptID) }
            reportConnected()
        case "mute": muted = value == "true"; reportInput()
        case "held":
            held = value == "true"
            if let attemptID { diagnostics?.mark("held_\(value)", id: attemptID) }
            reportInput()
        case "ended":
            if let attemptID { diagnostics?.end(value.isEmpty ? "system_ended" : value, id: attemptID) }
            hangup()
        case "error":
            if let attemptID { diagnostics?.end("audio_error", id: attemptID) }
            error = error ?? value
            hangup()
        default:
            if let attemptID, ["permission", "activation", "suspended"].contains(type) {
                diagnostics?.mark(value.isEmpty ? type : "\(type)_\(value)", id: attemptID)
            }
        }
    }

    private func reportConnected() {
        guard audioConnected, channelOpen, !connectedReported, let api, let id = attemptID else { return }
        connectedReported = true
        dialing = false
        let current = generation
        Task {
            guard !closed, current == generation else { return }
            do {
                let next = try await api.action(VoiceAction(action: "connected", attemptId: id))
                if !closed, current == generation { state = next; diagnostics?.mark("host_connected", id: id) }
            }
            catch { if !closed, current == generation { self.error = error.localizedDescription; hangup() } }
        }
    }

    func toggleMute() { muted.toggle(); audio.mute(muted); reportInput() }

    private func reportInput() {
        let inputMuted = muted || held
        guard hostHasCall, inputMuted != reportedInputMuted, let api, let id = attemptID else { return }
        reportedInputMuted = inputMuted
        inputRevision += 1
        let revision = inputRevision, current = generation
        Task {
            do {
                let next = try await api.action(VoiceAction(action: "input-state", attemptId: id, muted: inputMuted, inputRevision: revision))
                if !closed, current == generation, revision == inputRevision { state = next }
            } catch {
                guard !closed, current == generation else { return }
                self.error = self.error ?? "Your computer could not record whether the microphone is muted, so the call ended."
                hangup()
            }
        }
    }

    func hangup() {
        generation += 1
        workID += 1; working = false
        heartbeat?.cancel(); heartbeat = nil
        mediaRecovery?.cancel(); mediaRecovery = nil
        if let attemptID { diagnostics?.end("local_hangup", id: attemptID) }
        let current = generation
        dialing = false; audioConnected = false; channelOpen = false
        audio.end()
        let localAttempt = attemptID
        let id = localAttempt ?? hostHangupAttemptID ?? state?.attemptId
        let shouldStopHost = startSubmitted || hostHangupUnconfirmed || (localAttempt == nil && state?.hasCall == true)
        attemptID = nil
        startSubmitted = false
        guard shouldStopHost, let api, let id, state?.occupied != true else {
            stopPollingIfIdle()
            return
        }
        hostHangupPending = true
        hostHangupUnconfirmed = false
        hostHangupAttemptID = id
        Task {
            do {
                let next = try await api.action(VoiceAction(action: "stop", attemptId: id))
                if !closed, current == generation { state = next }
            }
            catch {
                if !closed, current == generation {
                    self.hostHangupPending = false
                    self.hostHangupUnconfirmed = true
                    if self.error == nil {
                        self.error = "Audio is off locally. Host hangup is unconfirmed: \(error.localizedDescription)"
                    }
                }
            }
        }
    }

    // An action owns `working` until it finishes or a hangup ends it, so an
    // action that outlives a hangup cannot clear a newer action's state.
    private func beginWork() -> Int {
        workID += 1
        working = true
        return workID
    }

    private func endWork(_ id: Int) {
        if workID == id { working = false }
    }

    func sendText() async {
        guard let api, !closed, !working, let id = attemptID, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return }
        let work = beginWork(); defer { endWork(work) }
        let current = generation
        let messageID = UUID().uuidString
        let submitted = text; text = ""
        do {
            let next = try await api.action(VoiceAction(action: "text", attemptId: id, text: submitted, messageId: messageID))
            if !closed, generation == current { state = next }
        }
        catch { if !closed, generation == current { self.error = "Text outcome is unknown. Check the conversation before resending. \(error.localizedDescription)" } }
    }

    func transfer() async {
        guard let api, !closed, !working, state?.phase == "connected", state?.occupied != true else { return }
        let work = beginWork()
        defer { endWork(work) }
        let current = generation
        do {
            let next = try await api.action(VoiceAction(action: "transfer", targetId: targetID.trimmingCharacters(in: .whitespacesAndNewlines)))
            if !closed, generation == current { state = next }
        } catch {
            if !closed, generation == current { self.error = error.localizedDescription }
        }
    }

    func interrupt() async {
        guard let api, !closed else { return }
        let current = generation
        do {
            let next = try await api.action(VoiceAction(action: "interrupt"))
            if !closed, generation == current { state = next }
        }
        catch { if !closed, generation == current { self.error = error.localizedDescription } }
    }

    func canSendKept(_ kept: VoiceKept) -> Bool {
        !closed && !working && state?.phase == "connected" && state?.occupied != true && state?.target?.id == kept.targetId
    }

    func sendKept(_ kept: VoiceKept) async {
        guard let api, canSendKept(kept) else { return }
        let work = beginWork()
        defer { endWork(work) }
        let current = generation
        do {
            let next = try await api.action(VoiceAction(action: "send-kept", attemptId: state?.attemptId, messageId: kept.messageId))
            if !closed, generation == current { state = next }
        } catch {
            if !closed, generation == current { self.error = error.localizedDescription }
        }
    }

    var stopTarget: VoiceStopTarget? {
        guard let state, let target = state.target, let attemptId = state.attemptId else { return nil }
        return VoiceStopTarget(id: target.id, routeMove: state.routeMove ?? 0, attemptId: attemptId)
    }

    func interruptTarget(_ stop: VoiceStopTarget) async {
        guard let api, !closed, !working, state?.phase == "connected", state?.occupied != true, stopTarget == stop else { return }
        let work = beginWork()
        defer { endWork(work) }
        let current = generation
        do {
            let next = try await api.action(VoiceAction(action: "target-interrupt", attemptId: stop.attemptId, targetId: stop.id, routeMove: stop.routeMove))
            if !closed, generation == current { state = next }
        } catch {
            if !closed, generation == current { self.error = error.localizedDescription }
        }
    }

    func startNewConversation() async {
        guard let api, canStartNewConversation else { return }
        let work = beginWork(); error = nil; generation += 1
        let current = generation
        defer { endWork(work) }
        do {
            let next = try await api.action(VoiceAction(action: "new"))
            guard !closed, generation == current else { return }
            state = next
            detail = nil
            activityError = nil
        } catch {
            guard !closed, generation == current else { return }
            self.error = error.localizedDescription
        }
    }

    var connectionTitle: String {
        if hostHangupPending { return "Audio off locally; confirming host hangup…" }
        if hostHangupUnconfirmed { return "Audio off locally; host hangup unconfirmed" }
#if os(macOS)
        if connectionError != nil { return "Reconnecting to Agenthail" }
#else
        if connectionError != nil { return "Reconnecting to your computer" }
#endif
        if audioConnected { return muted ? "Microphone muted" : "Connected" }
        if dialing { return "Connecting audio…" }
        switch state?.phase {
        case "starting", "negotiating": return "Connecting audio…"
        case "stopping": return "Ending call…"
        case "unknown": return "Connection needs attention"
        case "blocked": return "Voice unavailable"
        case "creating": return "Preparing orchestrator…"
        case "connected": return "Previous call needs hangup"
        case "ready", "idle", "ended": return "Ready to talk"
#if os(macOS)
        default: return "Connecting to Agenthail…"
#else
        default: return "Connecting to your computer…"
#endif
        }
    }

    func close() {
        guard !closed else { return }
        hangup()
        closed = true
        state = nil
        detail = nil
        polling?.cancel(); polling = nil
        activityRefresh?.cancel(); activityRefresh = nil
        audio.close()
    }
}

struct VoiceStopTarget: Equatable {
    let id: String
    let routeMove: Int
    let attemptId: String
}
