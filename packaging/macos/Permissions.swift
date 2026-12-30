// Only a local click requests access. A fresh process sees changes to a cached grant.
import AppKit

enum Permission: String, CaseIterable {
    case screen = "Privacy_ScreenCapture"
    case control = "Privacy_Accessibility"
    case notices = "Notifications"

    func alert() -> NSAlert {
        let alert = NSAlert()
        switch self {
        case .screen:
            alert.messageText = "Share your Mac’s screen and sound?"
            alert.informativeText = """
            Only devices you pair can receive a stream. Screen Recording lets them see the whole desktop, including notifications, and hear system audio. Without it you can set up Rubylight and pair devices, but can’t stream.

            In Privacy & Security, turn on Rubylight under Screen & System Audio Recording. You can turn it off there anytime. If it’s missing, drag it from Finder into the list.
            """
            alert.addButton(withTitle: "Open Screen Recording")
            alert.addButton(withTitle: "Set up later")
        case .control:
            alert.messageText = "Control your Mac from a paired device?"
            alert.informativeText = """
            Accessibility lets paired devices send keyboard and mouse input. They can open apps and change files just as you can. Choose Watch only to stream the picture and sound without granting access.

            In Privacy & Security → Accessibility, turn on Rubylight. If it’s missing, drag it from Finder into the list. Turn it off there anytime.
            """
            alert.addButton(withTitle: "Open Accessibility")
            alert.addButton(withTitle: "Watch only")
        case .notices:
            alert.messageText = "Show pairing requests and problems?"
            alert.informativeText = """
            Notifications let you know when a device wants to pair or the host needs attention. You can still check the console without them. Change this anytime in System Settings → Notifications → Rubylight.
            """
            alert.addButton(withTitle: "Allow notifications")
            alert.addButton(withTitle: "Not now")
        }
        alert.accessoryView = NSView(frame: NSRect(x: 0, y: 0, width: 400, height: 1))
        return alert
    }
}

extension Menu {
    func permissions(first: Bool = false) {
        checking?.invalidate()
        if !CGPreflightScreenCaptureAccess() { ask(.screen) }
        else if inputEnabled && !CGPreflightPostEventAccess() { ask(.control) }
        else if !first {
            NSWorkspace.shared.open(URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy")!)
        }
    }

    private func ask(_ permission: Permission, restart: Bool = false) {
        NSApp.activate(ignoringOtherApps: true)
        guard permission.alert().runModal() == .alertFirstButtonReturn else {
            if restart { send("restart") }
            return
        }
        if permission == .screen { _ = CGRequestScreenCaptureAccess() }
        else { _ = CGRequestPostEventAccess() }
        NSWorkspace.shared.activateFileViewerSelecting([bundle.bundleURL])
        let pane = "x-apple.systempreferences:com.apple.preference.security?" + permission.rawValue
        NSWorkspace.shared.open(URL(string: pane)!)
        let deadline = Date().addingTimeInterval(300)
        checking = Timer.scheduledTimer(withTimeInterval: 3, repeats: true) { [weak self] timer in
            guard let self, Date() < deadline else { timer.invalidate(); return }
            let probe = Process()
            probe.executableURL = executable
            probe.arguments = ["--preflight", permission.rawValue]
            probe.terminationHandler = { process in
                if process.terminationReason == .exit && process.terminationStatus == 0 {
                    DispatchQueue.main.async {
                        guard timer.isValid else { return }
                        timer.invalidate()
                        if permission == .screen && self.inputEnabled && !CGPreflightPostEventAccess() {
                            self.ask(.control, restart: true)
                        } else { self.send("restart") }
                    }
                }
            }
            try? probe.run()
        }
    }
}
