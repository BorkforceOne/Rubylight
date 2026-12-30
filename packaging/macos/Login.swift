// Per-user LaunchAgent. LaunchServices opens the app in the normal way at the next login.
// Toggling this setting must never start another copy or stop the running host.
import Foundation

struct LoginItem {
    let label: String
    let app: URL
    let home: URL

    var plist: URL {
        home.appendingPathComponent("Library/LaunchAgents").appendingPathComponent(label + ".plist")
    }
    var enabled: Bool { FileManager.default.fileExists(atPath: plist.path) }

    func register() throws {
        let folder = plist.deletingLastPathComponent()
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let job: [String: Any] = [
            "Label": label,
            "ProgramArguments": ["/usr/bin/open", "-gn", app.path, "--args", "--background"],
            "RunAtLoad": true,
            "LimitLoadToSessionType": "Aqua",
        ]
        let data = try PropertyListSerialization.data(fromPropertyList: job, format: .xml, options: 0)
        try data.write(to: plist, options: .atomic)
    }

    func unregister() throws {
        try FileManager.default.removeItem(at: plist)
        // The short-lived open job might still be registered in this login session.
        try? command("/bin/launchctl", ["bootout", "gui/\(getuid())/\(label)"])
    }
}
