import Foundation

extension AgenthailIOSModel {
    func projectWorktrees(_ project: ListedProject) async throws -> [SessionState] {
        let names = Dictionary(catalog.hosts.map { ($0.id, $0.name) }, uniquingKeysWith: { first, _ in first })
        var rows: [SessionState] = []
        for target in sessionListing.worktreeTargets(project) where target.host.reachable {
            let page = try await target.host.api.allPages(target.request)
            rows += page.map { HostCatalog.merge($0, servedBy: target.host.id, ownerName: { names[$0] }, reachable: true).row }
        }
        return rows
    }

    func cleanWorktree(_ sessionID: String, removeIgnored: [String]) async throws -> WorkState? {
        let (api, route) = try resolve(sessionID)
        return try await api.workClean(sessionID: route.sessionID, removeIgnored: removeIgnored)
    }
}
