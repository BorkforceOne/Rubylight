// Pin the installed certificate or Apple team. Only the original key may authorize migration.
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

struct Signer {
    let leaf: SecCertificate
    let team: String?

    init?(_ app: URL) {
        var code: SecStaticCode?
        var info: CFDictionary?
        guard SecStaticCodeCreateWithPath(app as CFURL, [], &code) == errSecSuccess,
              let code,
              SecCodeCopySigningInformation(code, SecCSFlags(rawValue: kSecCSSigningInformation), &info) == errSecSuccess,
              let values = info as? [String: Any],
              let chain = values[kSecCodeInfoCertificates as String] as? [SecCertificate],
              let first = chain.first else { return nil }
        leaf = first
        team = values[kSecCodeInfoTeamIdentifier as String] as? String
    }

    // Only the old signing key can designate a successor. Bind the authorization
    // to both our bundle ID and the future Developer ID team.
    func authorizes(_ newTeam: String, in candidate: URL) -> Bool {
        guard let key = SecCertificateCopyKey(leaf),
              let proof = try? Data(contentsOf: candidate.appendingPathComponent("Contents/Resources/DeveloperID.sig"))
        else { return false }
        let message = Data("io.github.ramazankara.rubylight:DeveloperID:\(newTeam)".utf8)
        return SecKeyVerifySignature(key, .rsaSignatureMessagePKCS1v15SHA256, message as CFData, proof as CFData, nil)
    }

    func verify(_ candidate: URL) throws {
        try command("/usr/bin/codesign", ["--verify", "--strict", "--deep", candidate.path])
        guard let next = Signer(candidate) else { throw Failure("The update has no signing certificate.") }
        if team == nil && SecCertificateCopyData(leaf) as Data == SecCertificateCopyData(next.leaf) as Data {
            return
        }
        guard let target = next.team, target.range(of: "^[A-Z0-9]{10}$", options: .regularExpression) != nil,
              team == target || (team == nil && authorizes(target, in: candidate)) else {
            throw Failure("The update is signed by a different publisher.")
        }
        try command("/usr/bin/codesign", ["--verify", "-R", "=" + requirement(target), candidate.path])
        try command("/usr/sbin/spctl", ["--assess", "--type", "execute", candidate.path])
    }
}

func requirement(_ team: String) -> String {
    "anchor apple generic and identifier \"io.github.ramazankara.rubylight\" and " +
    "certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = \"\(team)\""
}

func install(_ image: URL, version: String) throws {
    let app = Bundle.main.bundleURL
    guard let signer = Signer(app) else { throw Failure("A signed installation is required.") }
    try replace(app, image: image, version: version, verify: signer.verify)
}

// A busy image must not turn a completed installation into a reported failure.
func detachUpdate(_ mount: URL, run: (String, [String]) throws -> Void = command,
                  pause: () -> Void = { Thread.sleep(forTimeInterval: 1) }) {
    for attempt in 0...3 {
        if attempt > 0 { pause() }
        do {
            try run("/usr/bin/hdiutil", ["detach", mount.path])
            return
        } catch { continue }
    }
    do {
        try run("/usr/bin/hdiutil", ["detach", "-force", mount.path])
    } catch {
        NSLog("Rubylight could not eject the update image at %@: %@", mount.path, error.localizedDescription)
    }
}

func replace(_ app: URL, image: URL, version: String, verify: (URL) throws -> Void) throws {
    let files = FileManager.default
    let mount = files.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try files.createDirectory(at: mount, withIntermediateDirectories: false)
    defer { _ = rmdir(mount.path) }
    try command("/usr/bin/hdiutil", ["attach", "-readonly", "-nobrowse", "-noautoopen",
                                     "-mountpoint", mount.path, image.path])
    defer { detachUpdate(mount) }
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
    keepLatest(backup, for: app, identifier: Bundle.main.bundleIdentifier!)
}

func minimumSystem(_ value: String) throws -> OperatingSystemVersion {
    let numbers = value.split(separator: ".", omittingEmptySubsequences: false).map { Int($0) }
    guard (1...3).contains(numbers.count), numbers.allSatisfy({ ($0 ?? -1) >= 0 }) else {
        throw Failure("Invalid minimum macOS version.")
    }
    let parts = numbers.compactMap { $0 } + [0, 0]
    return OperatingSystemVersion(majorVersion: parts[0], minorVersion: parts[1], patchVersion: parts[2])
}
