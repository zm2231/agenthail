import Foundation

struct LocalSend: Identifiable, Equatable {
    var id = UUID()
    let text: String
    var attachments: [ComposerAttachment] = []
    // The names the daemon stored the attachments under, known once they are
    // uploaded; the timeline row names files by these.
    var uploaded: [UploadedAttachment]? = nil
    let sentAt: Date
    var status: String?
    var busyDelivery: String? = nil
    var failure: String? = nil
    var ask: FailedSendAsk? = nil
    var unconfirmed = false
    var retryStopped = false
    var turnOptions: MessageTurnOptions? = nil
    var queueID: Int64? = nil

    var canDelete: Bool { failure != nil && (ask?.offersDelete ?? true) }
    var keyExpired: Bool { failure == nil && SendKey.expired(sentAt) }
    var unconfirmedTitle: String? {
        guard unconfirmed, failure == nil else { return nil }
        if keyExpired { return "Not confirmed, and too old to retry. It may already have arrived; put it back to send it again as a new message." }
        return retryStopped ? "Not confirmed. It may already have arrived." : "Not confirmed yet · retrying"
    }

    static let clockSkew: TimeInterval = 5

    static func shown(_ sends: [LocalSend], queue: [QueueState]) -> [LocalSend] {
        let tray = Set(QueueSteer.waiting(queue).map(\.id))
        return sends.filter { send in send.queueID.map { !tray.contains($0) } ?? true }
    }

    static func queueID(of receipt: DeliveryReceipt?) -> Int64? {
        guard let receipt, receipt.status == "queued", (receipt.movedTo ?? "").isEmpty else { return nil }
        return receipt.queueId
    }

    var files: [AttachedFile] {
        attachments.map { AttachedFile(name: $0.name, bytes: $0.byteCount) }
    }

    // movedTo names the session that took a message this pane's session
    // could not, so the bubble does not claim it arrived here.
    static func label(for status: String?, waitingOn: String? = nil, steer: Bool = false, movedTo: String? = nil) -> String {
        if let movedTo, !movedTo.isEmpty {
            switch status {
            case "queued": return "Queued for \(movedTo)"
            case "submitted": return "Submitted to \(movedTo)"
            default: return "Sent to \(movedTo)"
            }
        }
        switch status {
        case "queued": return waitingOn.map { "Queued · Waiting on \($0)" } ?? "Queued"
        case "submitted": return "Submitted"
        default: return steer ? "Steer sent" : "Sent"
        }
    }

    static func label(for receipt: DeliveryReceipt?, steer: Bool = false, waitsOn: String = SessionState.unknownHolder) -> String {
        if let failure = receipt?.failure { return failure }
        if receipt?.evidence == "transport_accepted", let detail = receipt?.detail, !detail.isEmpty { return detail }
        let base = label(for: receipt?.status, waitingOn: receipt?.waitingOn == nil ? nil : waitsOn, steer: steer, movedTo: receipt?.movedTo)
        return PersonMessageNote.receiptLine(base, receipt: receipt)
    }

    // The timeline shows a send's typed text with its files split out. Images
    // go to the runtime natively and appear as separate attachment rows, so an
    // image-only send records no user text at all; a runtime without native
    // images receives them as files instead.
    static func reconcile(_ sends: [LocalSend], with items: [TimelineItem]) -> [LocalSend] {
        var candidates = items.filter { ($0.kind == "message" || $0.kind == "attachment") && $0.role == "user" }
        return sends.filter { send in
            guard send.failure == nil else { return true }
            let text = send.text.trimmingCharacters(in: .whitespacesAndNewlines)
            guard let index = candidates.firstIndex(where: { item in
                guard send.matches(item, text: text) else { return false }
                guard let raw = item.timestamp, let at = SessionTree.parseTimestamp(raw) else { return true }
                return at >= send.sentAt.addingTimeInterval(-clockSkew)
            }) else { return true }
            candidates.remove(at: index)
            return false
        }
    }

    private func matches(_ item: TimelineItem, text: String) -> Bool {
        let names = uploaded.map { $0.map(\.name) } ?? attachments.map(\.name)
        let fileNames = uploaded.map { $0.filter { !ComposerAttachments.imageMediaTypes.contains($0.mediaType) }.map(\.name) } ?? attachments.filter { !$0.isImage }.map(\.name)
        if item.kind == "attachment" {
            return text.isEmpty && fileNames.isEmpty && attachments.contains(where: \.isImage)
        }
        guard item.carries(text) else { return false }
        let delivered = (item.files ?? []).map(\.name)
        guard !text.isEmpty || !delivered.isEmpty else { return false }
        return Set(fileNames).isSubset(of: delivered) && delivered.allSatisfy(names.contains)
    }
}

extension ComposerStore.Saved.Send {
    init(refused row: LocalSend, in sessionID: String, spool: (ComposerAttachment) -> SpooledAttachment?) {
        let spooled: [SpooledAttachment?] = row.uploaded.map { $0.map { SpooledAttachment(id: UUID(), name: $0.name, mediaType: $0.mediaType, uploaded: $0) } } ?? row.attachments.map(spool)
        self.init(id: row.id, sessionID: sessionID, message: row.text, idempotencyKey: "", uploaded: row.uploaded?.map(\.id), wire: nil, hadAttachments: !row.attachments.isEmpty, sentAt: row.sentAt, busyDelivery: row.busyDelivery, files: row.uploaded, turnOptions: row.turnOptions, attachments: spooled.contains(nil) ? nil : spooled.compactMap { $0 }, failure: row.failure, askID: row.ask?.id)
    }

    func refusedRow(unspool: (SpooledAttachment) -> ComposerAttachment?) -> LocalSend? {
        guard let failure else { return nil }
        let restored = (attachments ?? []).map(unspool)
        guard !restored.contains(nil), !hadAttachments || attachments != nil else { return nil }
        return LocalSend(id: id, text: message, attachments: restored.compactMap { $0 }, uploaded: files, sentAt: sentAt ?? .distantPast, status: nil, busyDelivery: busyDelivery, failure: failure, ask: askID.map { FailedSendAsk(id: $0) }, turnOptions: turnOptions)
    }
}
