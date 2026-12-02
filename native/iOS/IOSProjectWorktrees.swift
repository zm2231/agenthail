import Foundation

extension AgenthailIOSModel {
    func projectWorktrees(_ project: ListedProject) async -> WorktreeListing {
        let names = Dictionary(catalog.hosts.map { ($0.id, $0.name) }, uniquingKeysWith: { first, _ in first })
        let hosts = sessionListing.worktreeHosts(project)
        var listing = WorktreeListing()
        var failures: [String] = []
        for host in hosts {
            guard host.reachable else {
                failures.append("\(host.name) can't be reached.")
                continue
            }
            do {
                let rows = try await host.api.projectWorktrees(project.state.id)
                listing.rows += rows.map { HostCatalog.merge($0, servedBy: host.id, ownerName: { names[$0] }, reachable: true).row }
            } catch where !error.isCancellation {
                let message = AgenthailAPIError.userMessage(error)
                failures.append(hosts.count > 1 ? "\(host.name): \(message)" : message)
            } catch {}
        }
        if !failures.isEmpty { listing.failure = ProjectWorktrees.loadFailure(failures.joined(separator: "\n")) }
        return listing
    }

    func cleanWorktree(_ sessionID: String, removeIgnored: [String]) async throws -> WorkState? {
        let (api, route) = try resolve(sessionID)
        return try await api.workClean(sessionID: route.sessionID, removeIgnored: removeIgnored)
    }
}
