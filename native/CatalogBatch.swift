import Foundation

struct CatalogRemoval: Equatable {
    let id: String
    let unlisted: Bool
    let rekeyedTo: String?
}

struct CatalogBatch {
    var snapshot: DashboardSnapshot
    var cursor: UInt64
    var removals: [CatalogRemoval] = []
    var upserted: [SessionState] = []
    var sessionsChanged = false
    var changed = false
    var needsSnapshot = false
}

extension DashboardSnapshot {
    func applyingCatalog(_ events: [CatalogStreamEvent], after cursor: UInt64) -> CatalogBatch {
        var batch = CatalogBatch(snapshot: self, cursor: cursor)
        for event in events where event.stream == "catalog" && event.seq > batch.cursor {
            batch.cursor = event.seq
            batch.apply(event)
        }
        if batch.sessionsChanged { batch.snapshot.totalSessions = batch.snapshot.sessions.count }
        return batch
    }
}

private extension CatalogBatch {
    mutating func apply(_ event: CatalogStreamEvent) {
        let data = event.data
        switch event.type {
        case "session.upserted":
            guard let changed = data.session else { needsSnapshot = true; return }
            if let index = snapshot.sessions.firstIndex(where: { $0.id == changed.id }) {
                snapshot.sessions[index] = changed
            } else {
                snapshot.sessions.append(changed)
            }
            upserted.append(changed)
            sessionsChanged = true
        case "session.queue":
            guard let id = data.sessionId, let count = data.queueCount,
                  let index = snapshot.sessions.firstIndex(where: { $0.id == id }) else { return }
            var row = snapshot.sessions[index]
            row.queueCount = count
            snapshot.sessions[index] = SessionDisplayKind.overlaid(row, over: snapshot.sessions[index])
            sessionsChanged = true
        case "session.removed":
            guard let id = data.sessionId else { needsSnapshot = true; return }
            snapshot.sessions.removeAll { $0.id == id }
            removals.append(CatalogRemoval(id: id, unlisted: data.reason == "unlisted", rekeyedTo: data.rekeyedTo))
            sessionsChanged = true
        case "decisions.changed":
            guard let rev = data.rev else { return }
            snapshot.decisionsRev = rev
        case "surface.health":
            guard let name = data.surface, let health = data.health,
                  let index = snapshot.surfaces.firstIndex(where: { $0.name == name }) else { needsSnapshot = true; return }
            let previous = snapshot.surfaces[index]
            // The daemon derives the repair from the runtime problem, and health events carry no repair.
            let repairs = data.runtime?.problem == previous.runtime?.problem
            snapshot.surfaces[index] = SurfaceState(name: name, connected: health == "healthy", error: health == "healthy" ? nil : data.detail, health: health, healthDetail: data.detail, capabilities: previous.capabilities, runtime: data.runtime, repairAction: repairs ? previous.repairAction : nil, repairLabel: repairs ? previous.repairLabel : nil)
        default:
            return
        }
        changed = true
    }
}
