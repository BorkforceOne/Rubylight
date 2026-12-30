// The installed signature supplies the Team ID. No team name is taken from the download.
import Foundation
import Security

struct Failure: LocalizedError {
    let message: String
    init(_ text: String) { message = text }
    var errorDescription: String? { message }
}

func command(_ executable: String, _ arguments: [String]) throws {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: executable)
    process.arguments = arguments
    process.standardOutput = FileHandle.nullDevice
    try process.run()
    process.waitUntilExit()
    if process.terminationStatus != 0 { throw Failure("\(executable) failed") }
}

func signingTeam(_ app: URL) -> String? {
    var code: SecStaticCode?
    var info: CFDictionary?
    guard SecStaticCodeCreateWithPath(app as CFURL, [], &code) == errSecSuccess,
          let code,
          SecCodeCopySigningInformation(code, SecCSFlags(rawValue: kSecCSSigningInformation), &info) == errSecSuccess,
          let team = (info as? [String: Any])?[kSecCodeInfoTeamIdentifier as String] as? String,
          team.range(of: "^[A-Z0-9]{10}$", options: .regularExpression) != nil else { return nil }
    return team
}

func requirement(_ team: String) -> String {
    "anchor apple generic and identifier \"io.github.ramazankara.rubylight\" and " +
    "certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = \"\(team)\""
}

func install(_ image: URL, version: String) throws {
    let app = Bundle.main.bundleURL
    guard let team = signingTeam(app) else { throw Failure("A Developer ID signature is required.") }
    try replace(app, image: image, version: version) { candidate in
        try command("/usr/bin/codesign", ["--verify", "--strict", "--deep", "-R", "=" + requirement(team), candidate.path])
        try command("/usr/sbin/spctl", ["--assess", "--type", "execute", candidate.path])
    }
}

func replace(_ app: URL, image: URL, version: String, verify: (URL) throws -> Void) throws {
    let files = FileManager.default
    let mount = files.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try files.createDirectory(at: mount, withIntermediateDirectories: false)
    defer { try? files.removeItem(at: mount) }
    try command("/usr/bin/hdiutil", ["attach", "-readonly", "-nobrowse", "-noautoopen",
                                     "-mountpoint", mount.path, image.path])
    defer { try? command("/usr/bin/hdiutil", ["detach", mount.path]) }
    let source = mount.appendingPathComponent("Rubylight.app")
    guard try source.resourceValues(forKeys: [.isSymbolicLinkKey]).isSymbolicLink == false else {
        throw Failure("Invalid application in disk image.")
    }
    let backup = app.deletingLastPathComponent().appendingPathComponent("Rubylight Previous \(UUID().uuidString)")
    try files.createDirectory(at: backup, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
    let staged = backup.appendingPathComponent("Rubylight.app")
    var swapped = false
    defer { if !swapped { try? files.removeItem(at: backup) } }
    try command("/usr/bin/ditto", [source.path, staged.path])
    try verify(staged)
    guard let bundle = Bundle(url: staged),
          bundle.bundleIdentifier == Bundle.main.bundleIdentifier,
          bundle.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String == version,
          let minimum = bundle.object(forInfoDictionaryKey: "LSMinimumSystemVersion") as? String,
          ProcessInfo.processInfo.isOperatingSystemAtLeast(try minimumSystem(minimum)),
          files.isExecutableFile(atPath: staged.appendingPathComponent("Contents/MacOS/rubylight-host").path)
    else { throw Failure("The app does not match this release or requires a newer macOS.") }
    guard renamex_np(staged.path, app.path, UInt32(RENAME_SWAP)) == 0 else {
        throw Failure("Could not replace Rubylight in this folder.")
    }
    swapped = true
}

func minimumSystem(_ value: String) throws -> OperatingSystemVersion {
    let numbers = value.split(separator: ".", omittingEmptySubsequences: false).map { Int($0) }
    guard (1...3).contains(numbers.count), numbers.allSatisfy({ ($0 ?? -1) >= 0 }) else {
        throw Failure("Invalid minimum macOS version.")
    }
    let parts = numbers.compactMap { $0 } + [0, 0]
    return OperatingSystemVersion(majorVersion: parts[0], minorVersion: parts[1], patchVersion: parts[2])
}
