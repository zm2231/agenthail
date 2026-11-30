import AppKit
import SwiftUI

struct MainWindowContent: View {
    let model: AgenthailModel
    let voice: VoiceController

    var body: some View {
        DesktopWindow(model: model)
            .frame(minHeight: 560)
            .environmentObject(voice)
            .textColors(model.interface)
    }
}

struct MainWindowReader: NSViewRepresentable {
    let model: AgenthailModel

    func makeNSView(context: Context) -> ReaderView {
        let view = ReaderView()
        view.onWindow = { [weak model] in model?.mainWindow = $0 }
        return view
    }

    func updateNSView(_ view: ReaderView, context: Context) {}

    final class ReaderView: NSView {
        var onWindow: ((NSWindow?) -> Void)?

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            onWindow?(window)
        }
    }
}
