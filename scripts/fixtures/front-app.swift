import AppKit

let app = NSApplication.shared
app.setActivationPolicy(.regular)
let window = NSWindow(contentRect: NSRect(x: 120, y: 160, width: 560, height: 240), styleMask: [.titled], backing: .buffered, defer: false)
window.title = CommandLine.arguments.dropFirst().first ?? "Front app"
window.makeKeyAndOrderFront(nil)
app.activate(ignoringOtherApps: true)
DispatchQueue.main.asyncAfter(deadline: .now() + 600) { exit(0) }
app.run()
