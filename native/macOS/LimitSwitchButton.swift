import SwiftUI

struct LimitSwitchButton: View {
    let offer: LimitResumeState.SwitchOffer
    let switchTo: (String) -> Void

    var body: some View {
        Button("Switch to \(offer.name)") { switchTo(offer.account) }
            .help(offer.reason.map { "Continue this session under \(offer.name), keeping its config directory: \($0)" } ?? "Continue this session under \(offer.name), keeping its config directory")
    }
}
