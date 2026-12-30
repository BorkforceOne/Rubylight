// The system launches the menu app. Keep AppKit off the streaming runtime's threads.
import AppKit
import UserNotifications

let bundle = Bundle.main
let args = CommandLine.arguments
let executable = bundle.executableURL!
let background = args.contains("--background")
let files = FileManager.default
func fail(_ error: Error) -> Never {
    FileHandle.standardError.write(Data((error.localizedDescription + "\n").utf8))
    exit(1)
}
if args.count == 4 && args[1] == "--install" {
    do { try install(URL(fileURLWithPath: args[2]), version: args[3]); exit(0) }
    catch { fail(error) }
}
if args.count == 3 && args[1] == "--preflight" {
    let allowed = args[2] == Permission.screen.rawValue ? CGPreflightScreenCaptureAccess() : CGPreflightPostEventAccess()
    exit(allowed ? 0 : 1)
}

if needsInstallation(bundle.bundleURL) {
    if !background {
        NSApplication.shared.activate(ignoringOtherApps: true)
        let alert = NSAlert()
        alert.messageText = "Move Rubylight to Applications first"
        alert.informativeText = "Open the copy in Applications so permissions, login and updates keep working."
        alert.addButton(withTitle: "Show in Finder")
        alert.addButton(withTitle: "Quit")
        if alert.runModal() == .alertFirstButtonReturn {
            NSWorkspace.shared.activateFileViewerSelecting([bundle.bundleURL])
        }
    }
    exit(0)
}

let profile = files.homeDirectoryForCurrentUser.appendingPathComponent("Library/Application Support/Rubylight")
do { try files.createDirectory(at: profile, withIntermediateDirectories: true) } catch { fail(error) }
let lock = open(profile.appendingPathComponent(".menu.lock").path, O_CREAT | O_RDWR | O_CLOEXEC, 0o600)
guard lock >= 0 else { fail(Failure("Cannot open the Rubylight profile.")) }
guard flock(lock, LOCK_EX | LOCK_NB) == 0 else { exit(0) }
signal(SIGPIPE, SIG_IGN)

final class Supervisor: NSObject, NSApplicationDelegate {
    var child: Process?
    var channel: FileHandle?
    var crashes = CrashHistory()
    var stopping = false
    let menu = Menu()
    var buffer = Data()

    func applicationDidFinishLaunching(_ notification: Notification) {
        menu.send = { [weak self] action in
            try? self?.channel?.write(contentsOf: Data((action + "\n").utf8))
        }
        start()
    }
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        menu.send("open")
        return false
    }
    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard let child, child.isRunning else { return .terminateNow }
        stopping = true
        child.terminate()
        return .terminateLater
    }
    func start() {
        var sockets = [Int32](repeating: -1, count: 2)
        guard socketpair(AF_UNIX, SOCK_STREAM, 0, &sockets) == 0 else { exit(1) }
        let parent = FileHandle(fileDescriptor: sockets[0], closeOnDealloc: true)
        let input = FileHandle(fileDescriptor: sockets[1], closeOnDealloc: true)
        let process = Process()
        process.executableURL = executable.deletingLastPathComponent().appendingPathComponent("rubylight-host")
        process.arguments = ["--assets", bundle.resourceURL!.appendingPathComponent("web").path,
                             "--config-dir", profile.path]
        var environment = ProcessInfo.processInfo.environment
        environment["RUBYLIGHT_MENU"] = "1"
        environment["RUBYLIGHT_SIGNED_APP"] = nil
        if Signer(bundle.bundleURL) != nil && files.isWritableFile(atPath: bundle.bundleURL.deletingLastPathComponent().path) {
            environment["RUBYLIGHT_SIGNED_APP"] = "1"
        }
        process.environment = environment
        process.standardInput = input
        process.terminationHandler = { process in
            DispatchQueue.main.async { self.finished(process) }
        }
        channel = parent
        child = process
        buffer.removeAll()
        parent.readabilityHandler = { handle in
            let bytes = handle.availableData
            if bytes.isEmpty { handle.readabilityHandler = nil; return }
            DispatchQueue.main.async {
                guard self.channel === handle else { return }
                self.buffer.append(bytes)
                while let end = self.buffer.firstIndex(of: 10) {
                    let line = self.buffer.prefix(upTo: end)
                    if let message = try? JSONSerialization.jsonObject(with: line) as? [String: Any] {
                        self.menu.receive(message)
                    }
                    self.buffer.removeSubrange(...end)
                }
            }
        }
        do { try process.run() } catch {
            parent.readabilityHandler = nil
            channel = nil
            child = nil
            retryAfterFailure()
            return
        }
        try? input.close()
    }
    func finished(_ process: Process) {
        channel?.readabilityHandler = nil
        channel = nil
        child = nil
        if stopping { NSApp.reply(toApplicationShouldTerminate: true); return }
        if process.terminationReason == .exit {
            if process.terminationStatus == 0 { NSApp.terminate(nil); return }
            if process.terminationStatus == 75 {
                // Reload the launcher too. The new bundle may have replaced us.
                let argv = [strdup(executable.path), strdup("--background"), nil]
                execv(executable.path, argv)
                fail(Failure("Could not restart Rubylight."))
            }
        }
        retryAfterFailure()
    }
    func retryAfterFailure() {
        if crashes.shouldStop() {
            let advice = recoveryAdvice(for: bundle.bundleURL, identifier: bundle.bundleIdentifier!)
            if background {
                menu.notify("Rubylight stopped", advice)
            } else {
                let alert = NSAlert()
                alert.messageText = "Rubylight stopped three times in a minute"
                alert.informativeText = advice
                alert.runModal()
            }
            NSApp.terminate(nil)
            return
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 2) { self.start() }
    }
}

let application = NSApplication.shared
let supervisor = Supervisor()
application.delegate = supervisor
application.run()
