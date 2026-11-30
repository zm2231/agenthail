import Foundation
import Observation

@MainActor
@Observable
final class Outbox {
    private(set) var rows: [String: [LocalSend]] = [:]
    @ObservationIgnored private let queue = SendQueue()
    @ObservationIgnored var api: () -> AgenthailAPI? = { nil }
    @ObservationIgnored var resolve: (String) -> String = { $0 }
    @ObservationIgnored var waitsOn: (String) -> String = { _ in SessionState.unknownHolder }
    @ObservationIgnored var returnToComposer: (LocalSend, String) -> Void = { _, _ in }
    @ObservationIgnored var changed: () -> Void = {}
    @ObservationIgnored var notice: (String?) -> Void = { _ in }
    @ObservationIgnored var keep: (PendingSend) async -> Void = { _ in }
    @ObservationIgnored private var completions: [UUID: (Bool) -> Void] = [:]
    @ObservationIgnored private var kept: [UUID: KeptDelivery] = [:]

    func saved(spool: (ComposerAttachment) -> SpooledAttachment?) -> [ComposerStore.Saved.Send] {
        queue.pending.values.joined().map { ComposerStore.Saved.Send($0, spool: spool) }
    }

    func savedRefused(spool: (ComposerAttachment) -> SpooledAttachment?) -> [ComposerStore.Saved.Send] {
        rows.flatMap { session, sends in sends.filter { $0.failure != nil }.map { ComposerStore.Saved.Send(refused: $0, in: session, spool: spool) } }
    }

    init() {
        queue.deliver = { [weak self] send in await self?.deliver(send) ?? .unconfirmed }
        queue.changed = { [weak self] in self?.follow() }
        queue.refused = { [weak self] send, reason in self?.refuse(send, reason) }
        queue.unconfirmed = { [weak self] send in self?.finish(send.id, delivered: false) }
    }

    func send(_ text: String, attachments: [ComposerAttachment], to sessionID: String, busyDelivery: String?, turnOptions: MessageTurnOptions? = nil, completion: ((Bool) -> Void)?) {
        let pending = PendingSend(sessionID: sessionID, message: text, attachments: attachments, busyDelivery: busyDelivery, turnOptions: turnOptions)
        rows[sessionID, default: []].append(LocalSend(id: pending.id, text: text, attachments: attachments, sentAt: pending.sentAt, status: nil, busyDelivery: busyDelivery, turnOptions: pending.turnOptions))
        if let completion { completions[pending.id] = completion }
        queue.add(pending)
    }

    func record(_ row: LocalSend, in sessionID: String) {
        rows[resolve(sessionID), default: []].append(row)
    }

    func retry(_ row: LocalSend, in sessionID: String) {
        let session = resolve(sessionID)
        if let pending = held(row, in: session) {
            queue.retry(pending)
            return
        }
        guard row.failure != nil else { return }
        // The daemon keeps a refusal under its key, so the retry is a new request.
        var pending = PendingSend(id: row.id, sessionID: session, message: row.text, attachments: row.attachments, uploaded: row.uploaded?.map(\.id), busyDelivery: row.busyDelivery, turnOptions: row.turnOptions)
        pending.files = row.uploaded
        update(row.id, in: session) {
            $0.failure = nil
            $0.ask = nil
        }
        queue.add(pending)
    }

    func putBack(_ row: LocalSend, in sessionID: String) {
        let session = resolve(sessionID)
        guard let pending = held(row, in: session) else { return }
        queue.remove(pending)
        finish(row.id, delivered: false)
        drop(row.id, in: session)
        returnToComposer(row, session)
    }

    func discard(_ row: LocalSend, in sessionID: String) {
        let session = resolve(sessionID)
        if let pending = held(row, in: session) { queue.remove(pending) }
        finish(row.id, delivered: false)
        drop(row.id, in: session)
    }

    func delete(_ row: LocalSend, in sessionID: String) {
        guard row.canDelete else { return }
        let session = resolve(sessionID)
        guard let ask = row.ask else {
            discard(row, in: session)
            return
        }
        guard let api = api() else { return }
        Task {
            do {
                _ = try await api.respond(sessionID: session, requestID: ask.id, decision: .choose(FailedSendAsk.delete))
                notice(nil)
                discard(row, in: resolve(session))
            } catch {
                switch SettledAsk.of(error) {
                case .gone:
                    notice(nil)
                    discard(row, in: resolve(session))
                case .resent:
                    notice(SettledAsk.resentNotice)
                    discard(row, in: resolve(session))
                case nil:
                    notice(AgenthailAPIError.userMessage(error))
                    readAsk(ask, of: row.id, in: resolve(session))
                }
            }
        }
    }

    func deleted(ask askID: String) {
        for (session, sends) in rows {
            for row in sends where row.ask?.id == askID {
                discard(row, in: session)
            }
        }
    }

    func readAsks() {
        for (session, sends) in rows {
            for row in sends {
                if let ask = row.ask, ask.choices.isEmpty { readAsk(ask, of: row.id, in: session) }
            }
        }
    }

    private func readAsk(_ ask: FailedSendAsk, of id: UUID, in sessionID: String) {
        guard let api = api() else { return }
        Task {
            let requests = try? await api.requests(sessionID: sessionID)
            update(id, in: sessionID) { row in
                guard row.ask?.id == ask.id else { return }
                row.ask = requests.map(ask.reading) ?? FailedSendAsk(id: ask.id)
            }
        }
    }

    func dropQueued(_ queueID: Int64, in sessionID: String) {
        let session = resolve(sessionID)
        rows[session]?.removeAll { $0.queueID == queueID }
    }

    func reconcile(_ items: [TimelineItem], for sessionID: String) {
        guard let sends = rows[sessionID] else { return }
        rows[sessionID] = LocalSend.reconcile(sends, with: items)
    }

    func carry(_ rekeys: SessionRekeys) {
        queue.carry(rekeys)
        for session in Array(rows.keys) where resolve(session) != session {
            let target = resolve(session)
            rows[target] = (rows[target] ?? []) + (rows.removeValue(forKey: session) ?? [])
        }
    }

    func wake() {
        queue.wake()
    }

    // The sends that cannot resume go back to the composer before restoring saves, so a kill in between loses neither.
    func restore(_ saved: [ComposerStore.Saved.Send], refused: [ComposerStore.Saved.Send] = [], unspool: (SpooledAttachment) -> ComposerAttachment?, lost: ([ComposerStore.Saved.Send]) -> Void) {
        let resumable = saved.compactMap { $0.resumable(unspool: unspool) }
        let failed = refused.compactMap { record in record.refusedRow(unspool: unspool).map { (record.sessionID, $0) } }
        let restoredIDs = Set(resumable.map(\.id) + failed.map(\.1.id))
        lost((saved + refused).filter { !restoredIDs.contains($0.id) })
        var restored = Dictionary(grouping: failed, by: \.0).mapValues { $0.map(\.1) }
        for send in resumable {
            restored[send.sessionID, default: []].append(LocalSend(id: send.id, text: send.message, attachments: send.attachments, uploaded: send.files, sentAt: send.sentAt, status: nil, busyDelivery: send.busyDelivery, unconfirmed: true, turnOptions: send.turnOptions))
        }
        for (session, sends) in restored {
            rows[session] = sends.sorted { $0.sentAt < $1.sentAt } + (rows[session] ?? [])
        }
        queue.restore(resumable)
        for (session, row) in failed {
            if let ask = row.ask { readAsk(ask, of: row.id, in: session) }
        }
    }

    private func deliver(_ send: PendingSend) async -> SendOutcome {
        kept[send.id] = nil
        guard let api = api() else { return .unconfirmed }
        do {
            var uploaded = send.uploaded
            if uploaded == nil {
                let session = resolve(send.sessionID)
                await keep(send)
                let stored = try await queue.upload(send) { try await api.upload($0, sessionID: session) }
                update(send.id, in: send.sessionID) { $0.uploaded = stored }
                uploaded = stored.map(\.id)
            }
            let wire = try send.wire ?? api.instructionWire(sessionID: resolve(send.sessionID), message: send.message, busyDelivery: send.busyDelivery, author: "person", attachments: uploaded ?? [], turnOptions: send.turnOptions, idempotencyKey: send.idempotencyKey)
            if send.wire == nil { queue.setWire(wire, for: send) }
            let receipt = try await api.send(wire)
            let outcome = SendOutcome.of(receipt.result)
            guard outcome == .answered else { return outcome }
            update(send.id, in: send.sessionID) {
                $0.status = LocalSend.label(for: receipt.result, waitsOn: waitsOn(send.sessionID))
                $0.queueID = LocalSend.queueID(of: receipt.result)
                $0.unconfirmed = false
                $0.retryStopped = false
            }
            finish(send.id, delivered: true)
            return .answered
        } catch {
            if let delivery = error as? KeptDelivery { kept[send.id] = delivery }
            return .of(error)
        }
    }

    private func refuse(_ send: PendingSend, _ reason: String) {
        let ask = kept.removeValue(forKey: send.id).map { FailedSendAsk(id: $0.askID) }
        update(send.id, in: send.sessionID) {
            $0.failure = reason
            $0.ask = ask
            $0.unconfirmed = false
            $0.retryStopped = false
        }
        finish(send.id, delivered: false)
        changed()
        if let ask { readAsk(ask, of: send.id, in: resolve(send.sessionID)) }
    }

    private func follow() {
        for (session, sends) in queue.pending {
            for send in sends {
                update(send.id, in: session) {
                    $0.unconfirmed = send.unconfirmed
                    $0.retryStopped = send.retryStopped
                }
            }
        }
        changed()
    }

    private func finish(_ id: UUID, delivered: Bool) {
        completions.removeValue(forKey: id)?(delivered)
    }

    private func held(_ row: LocalSend, in session: String) -> PendingSend? {
        queue.pending[session]?.first { $0.id == row.id }
    }

    private func drop(_ id: UUID, in session: String) {
        rows[session]?.removeAll { $0.id == id }
        if rows[session]?.isEmpty == true { rows[session] = nil }
        changed()
    }

    private func update(_ id: UUID, in sessionID: String, _ change: (inout LocalSend) -> Void) {
        let session = resolve(sessionID)
        guard let index = rows[session]?.firstIndex(where: { $0.id == id }) else { return }
        var row = rows[session]![index]
        change(&row)
        if row != rows[session]![index] { rows[session]![index] = row }
    }
}
