import Foundation

let identifier = Bundle.main.bundleIdentifier
let native = identifier == "com.agenthail.app"
let marker = native ? "legacy-fixture-started" : "unrelated-fixture-started"
let directory = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".agenthail", isDirectory: true)
try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
let processID = "\(ProcessInfo.processInfo.processIdentifier)\n".data(using: .utf8)
if native {
    let lock = open(directory.appendingPathComponent("menu-app.lock").path, O_CREAT | O_RDWR, 0o600)
    guard lock >= 0, flock(lock, LOCK_EX | LOCK_NB) == 0, ftruncate(lock, 0) == 0 else { exit(1) }
    processID?.withUnsafeBytes { _ = write(lock, $0.baseAddress, $0.count) }
}
FileManager.default.createFile(atPath: directory.appendingPathComponent(marker).path, contents: processID)
RunLoop.current.run()
