import Foundation

struct ComposerContext: Equatable {
    let sessionID: String
    let busy: Bool
    let waiting: Bool
    let capabilities: Capabilities
    let readOnly: Bool
    let turnSettings: [TurnSetting]?

    init(_ detail: SessionDetail) {
        sessionID = detail.session.id
        let archived = detail.archived == true
        busy = !archived && detail.session.status == "busy"
        waiting = !archived && detail.session.waitingOn != nil
        capabilities = detail.capabilities
        readOnly = detail.readOnly
        turnSettings = detail.turnSettings
    }
}
