// Menu items retain the exact game ID displayed, even if a different game starts meanwhile.
import AppKit
import ServiceManagement
import UserNotifications

final class Menu: NSObject, NSMenuDelegate {
    let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    let login = SMAppService.agent(plistName: bundle.bundleIdentifier! + ".plist")
    var send: (String) -> Void = { _ in }
    var state = "Starting Rubylight…"
    var problem: String?
    var update: String?
    var bitrate: [String: Any]?
    var game: String?
    var app: String?
    var hidden = false
    var inputEnabled = false
    var started = false
    var checking: Timer?
    var changedSigner = false

    override init() {
        super.init()
        let menu = NSMenu()
        menu.delegate = self
        item.menu = menu
        refresh()
    }
    func refresh() {
        item.button?.image = NSImage(systemSymbolName: problem == nil ? "display" : "exclamationmark.triangle",
                                     accessibilityDescription: "Rubylight")
        item.button?.toolTip = problem ?? state
    }
    func menuNeedsUpdate(_ menu: NSMenu) {
        menu.removeAllItems()
        func add(_ title: String, _ action: String? = nil) {
            let entry = menu.addItem(withTitle: title, action: action == nil ? nil : #selector(choose), keyEquivalent: "")
            entry.target = self
            entry.representedObject = action
        }
        add(state)
        if let problem { add(problem, "problem") }
        add("Open Rubylight", "open")
        add("Pair a device…", "pair")
        add("Enter PIN…", "pin")
        if !hidden {
            if let title = bitrate?["title"] as? String, let choices = bitrate?["choices"] as? [[String: Any]] {
                add(title)
                let submenu = NSMenu()
                submenu.autoenablesItems = false
                for choice in choices {
                    guard let text = choice["label"] as? String else { continue }
                    let row = submenu.addItem(withTitle: text, action: #selector(choose), keyEquivalent: "")
                    row.target = self
                    row.representedObject = choice["command"]
                    row.state = choice["checked"] as? Bool == true ? .on : .off
                    row.isEnabled = choice["enabled"] as? Bool == true
                }
                menu.items.last?.submenu = submenu
            }
            if let app, let game { add("Quit " + app, "game " + game) }
            add("Disconnect devices", "disconnect")
        }
        menu.addItem(.separator())
        if changedSigner { add("Apple signing changed. Allow access again…", "permissions") }
        add("Review permissions…", "permissions")
        add("Notifications…", "notifications")
        add("Start at login", "login")
        menu.items.last?.state = login.status == .enabled ? .on : .off
        if let update { add("Update to " + update + "…", "update") }
        else { add("Check for updates…", "check") }
        if !hidden {
            menu.addItem(.separator())
            add("Back up settings", "backup")
            add("Restore settings…", "restore")
            menu.addItem(.separator())
            add("Restart Rubylight", "restart")
            add("Quit Rubylight", "quit")
        }
    }
    @objc func choose(_ sender: NSMenuItem) {
        guard let command = sender.representedObject as? String else { return }
        switch command {
        case "permissions": permissions()
        case "notifications":
            if Permission.notices.alert().runModal() == .alertFirstButtonReturn {
                UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound]) { _, _ in }
            }
        case "login":
            do {
                switch login.status {
                case .enabled: try login.unregister()
                case .requiresApproval: SMAppService.openSystemSettingsLoginItems()
                default: try login.register()
                }
                if login.status == .requiresApproval { SMAppService.openSystemSettingsLoginItems() }
            } catch { NSAlert(error: error).runModal() }
        default: send(command)
        }
    }
    func notify(_ title: String, _ text: String, request: String? = nil) {
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = text
        UNUserNotificationCenter.current().add(UNNotificationRequest(
            identifier: request ?? UUID().uuidString, content: content, trigger: nil))
    }
    func receive(_ message: [String: Any]) {
        if let hide = message["hidden"] as? Bool { hidden = hide }
        if message["port"] != nil {
            state = "Rubylight is ready"
            inputEnabled = message["input"] as? Bool ?? false
            if !started, let signer = Signer(bundle.bundleURL) {
                let key = "ProjectSignedInstallation"
                let defaults = UserDefaults.standard
                changedSigner = signer.team != nil && defaults.bool(forKey: key)
                if changedSigner {
                    notify("Rubylight now uses Apple Developer ID",
                           "macOS will ask for permissions again. Choose Review permissions in the Rubylight menu.")
                }
                defaults.set(signer.team == nil, forKey: key)
            }
            if !started && !background {
                // Give the console listener a chance to start accepting connections.
                DispatchQueue.main.asyncAfter(deadline: .now() + 1) {
                    self.send("open")
                    self.permissions(first: true)
                }
            }
            started = true
        }
        if let text = message["state"] as? String {
            state = text
            game = message["game"] as? String
            app = message["app"] as? String
        }
        if message["problem"] != nil {
            let next = message["problem"] as? String
            if let next, next != problem { notify("Rubylight", next) }
            problem = next
        }
        if message["bitrate"] != nil { bitrate = message["bitrate"] as? [String: Any] }
        if message["update"] != nil { update = message["update"] as? String }
        if let title = message["title"] as? String, let text = message["text"] as? String {
            notify(title, text, request: message["request"] as? String)
        }
        if let id = message["remove"] as? String {
            UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: [id])
        }
        refresh()
    }

}
