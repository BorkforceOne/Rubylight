// Keep login and privacy settings tied to a persistent installation.
import Foundation

// A disk image is read-only. An external drive, also under /Volumes, is a fine place for an app.
func needsInstallation(_ app: URL, readOnly: (URL) -> Bool = onReadOnlyVolume) -> Bool {
    let path = app.standardizedFileURL.path
    return path.contains("/AppTranslocation/") || (path.hasPrefix("/Volumes/") && readOnly(app))
}

func onReadOnlyVolume(_ app: URL) -> Bool {
    (try? app.resourceValues(forKeys: [.volumeIsReadOnlyKey]).volumeIsReadOnly) == true
}

private let previous = "Rubylight Previous"

func backups(for app: URL, identifier: String) -> [URL] {
    let files = FileManager.default
    let parent = app.deletingLastPathComponent()
    let entries = (try? files.contentsOfDirectory(at: parent, includingPropertiesForKeys: nil)) ?? []
    return entries.filter { folder in
        let name = folder.lastPathComponent
        if name != previous {
            let prefix = previous + " "
            guard name.hasPrefix(prefix), let uuid = UUID(uuidString: String(name.dropFirst(prefix.count))),
                  name == prefix + uuid.uuidString else { return false }
        }
        let copy = folder.appendingPathComponent("Rubylight.app")
        let info = copy.appendingPathComponent("Contents/Info.plist")
        let components = [folder, copy, info.deletingLastPathComponent(), info]
        guard components.allSatisfy({ (try? $0.resourceValues(forKeys: [.isSymbolicLinkKey]).isSymbolicLink) == false }),
              (try? files.contentsOfDirectory(atPath: folder.path)) == ["Rubylight.app"],
              let data = try? Data(contentsOf: info),
              let plist = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any]
        else { return false }
        return plist["CFBundleIdentifier"] as? String == identifier
    }
}

// Only run after the atomic swap. Never overwrite an unrelated file at the preferred name.
func keepLatest(_ latest: URL, for app: URL, identifier: String) {
    let files = FileManager.default
    let target = app.deletingLastPathComponent().appendingPathComponent(previous)
    for old in backups(for: app, identifier: identifier) where old.lastPathComponent != latest.lastPathComponent {
        try? files.removeItem(at: old.appendingPathComponent("Rubylight.app"))
        _ = rmdir(old.path)
    }
    try? files.moveItem(at: latest, to: target)
}

func recoveryAdvice(for app: URL, identifier: String) -> String {
    guard let folder = backups(for: app, identifier: identifier).first else {
        return "Open Rubylight again to retry."
    }
    return "To go back, replace Rubylight with the copy in \(folder.lastPathComponent) beside the app."
}

struct CrashHistory {
    private var failures = [Date]()

    mutating func shouldStop(at now: Date = Date()) -> Bool {
        failures.removeAll { now.timeIntervalSince($0) >= 60 }
        failures.append(now)
        return failures.count >= 3
    }
}
