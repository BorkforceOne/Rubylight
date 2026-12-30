"""Portable checks of the release plan. Run without Xcode or a signing identity."""
from pathlib import Path
import plistlib
import subprocess
import sys
import tempfile
import unittest
import uuid
from unittest.mock import patch

import package


class MacPackage(unittest.TestCase):
    def test_bundle_identity_and_version(self):
        info = package.info("8.2.1-rc.2")
        self.assertEqual(info["CFBundleVersion"], "8.2.1")
        self.assertEqual(info["CFBundleShortVersionString"], "8.2.1-rc.2")
        self.assertEqual(info["CFBundleIdentifier"], "io.github.ramazankara.rubylight")
        self.assertEqual(info["LSMinimumSystemVersion"], "13.0")
        self.assertTrue(info["LSUIElement"])
        for bad in ("v8.2.1", "../8.2.1", "8"):
            with self.assertRaises(ValueError):
                package.info(bad)

    @unittest.skipUnless(sys.platform == "darwin", "requires Swift on macOS")
    def test_login_opens_installed_bundle_in_background(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            main = root / "main.swift"
            main.write_text("""
import Foundation
func command(_ executable: String, _ arguments: [String]) throws {}
let home = URL(fileURLWithPath: CommandLine.arguments[1])
let item = LoginItem(label: "test.login", app: home.appendingPathComponent("My Host.app"), home: home)
try item.register()
precondition(item.enabled)
let data = try Data(contentsOf: item.plist)
try item.unregister()
precondition(!item.enabled)
FileHandle.standardOutput.write(data)
""")
            binary = root / "login"
            subprocess.run(["xcrun", "swiftc", Path(__file__).with_name("Login.swift"),
                            main, "-o", binary], check=True)
            job = plistlib.loads(subprocess.check_output([binary, root]))
            self.assertTrue(job["RunAtLoad"])
            self.assertEqual(job["ProgramArguments"],
                             ["/usr/bin/open", "-gn", str(root / "My Host.app"), "--args", "--background"])

    @unittest.skipUnless(sys.platform == "darwin", "requires Swift on macOS")
    def test_install_paths_backup_rotation_and_crash_limit(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work).resolve()
            main = root / "main.swift"
            main.write_text("""
import Foundation
let mounted = URL(fileURLWithPath: "/Volumes/Rubylight/Rubylight.app")
precondition(needsInstallation(mounted, readOnly: { _ in true }))
precondition(!needsInstallation(mounted, readOnly: { _ in false }))
let translocated = "/private/var/folders/x/AppTranslocation/UUID/d/Rubylight.app"
precondition(needsInstallation(URL(fileURLWithPath: translocated), readOnly: { _ in false }))
precondition(!needsInstallation(URL(fileURLWithPath: "/Applications/Rubylight.app"), readOnly: { _ in true }))
precondition(onReadOnlyVolume(URL(fileURLWithPath: "/System/Library")))
precondition(!onReadOnlyVolume(FileManager.default.temporaryDirectory))
var history = CrashHistory()
let now = Date()
for t in [0.0, 20, 60] { precondition(!history.shouldStop(at: now.addingTimeInterval(t))) }
precondition(history.shouldStop(at: now.addingTimeInterval(61)))

let root = URL(fileURLWithPath: CommandLine.arguments[1])
let mount = root.appendingPathComponent("test image")
for busy in [0, 2, 4, 5] {
    var calls = 0
    var pauses = 0
    detachUpdate(mount, run: { tool, args in
        precondition(tool == "/usr/bin/hdiutil")
        precondition(args == (calls < 4 ? ["detach", mount.path] : ["detach", "-force", mount.path]))
        calls += 1
        if calls <= busy { throw Failure("busy") }
    }, pause: { pauses += 1 })
    precondition(calls == min(5, busy + 1) && pauses == min(3, busy))
}
let app = root.appendingPathComponent("Rubylight.app")
let latest = root.appendingPathComponent(CommandLine.arguments[2])
keepLatest(latest, for: app, identifier: "test.host")
precondition(recoveryAdvice(for: app, identifier: "test.host").contains("Rubylight Previous"))
""")
            binary = root / "installation"
            subprocess.run(["xcrun", "swiftc", Path(__file__).with_name("Installation.swift"),
                            Path(__file__).with_name("Update.swift"), main, "-o", binary], check=True)

            def copy(name, identifier="test.host"):
                folder = root / name
                contents = folder / "Rubylight.app/Contents"
                contents.mkdir(parents=True)
                (contents / "Info.plist").write_bytes(plistlib.dumps({"CFBundleIdentifier": identifier}))
                return folder

            def legacy(identifier="test.host"):
                return copy("Rubylight Previous " + str(uuid.uuid4()).upper(), identifier)

            old = legacy()
            wrong = legacy("another.app")
            extra = legacy()
            (extra / "notes").touch()
            unrelated = copy("Rubylight Previous notes")
            link = root / ("Rubylight Previous " + str(uuid.uuid4()).upper())
            link.symlink_to(unrelated)
            plain = root / "Rubylight Previous"
            for version in ("one", "two"):
                latest = legacy()
                (latest / "Rubylight.app/version").write_text(version)
                subprocess.run([binary, root, latest.name], check=True)
                self.assertEqual((plain / "Rubylight.app/version").read_text(), version)
                self.assertFalse(latest.exists())
                self.assertFalse(old.exists())
                for folder in (wrong, extra, unrelated, link):
                    self.assertTrue((folder / "Rubylight.app/Contents/Info.plist").is_file())
            (plain / "notes").touch()
            latest = legacy()
            subprocess.run([binary, root, latest.name], check=True)
            self.assertTrue((plain / "notes").exists())
            self.assertTrue(latest.exists())

    def test_library_paths_and_os_floor(self):
        with patch.object(package, "run"), patch.object(package.desktop, "minimum_version") as minimum, \
                patch.object(package.desktop, "dependencies") as libraries:
            minimum.return_value = (13, 0)
            libraries.return_value = ["/usr/lib/libSystem.B.dylib"]
            package.check_binary(Path("Rubylight"))
            minimum.return_value = (14, 0)
            with self.assertRaisesRegex(ValueError, "newer macOS"):
                package.check_binary(Path("Rubylight"))
            minimum.return_value = (11, 0)
            libraries.return_value = ["/opt/homebrew/lib/libopus.dylib"]
            with self.assertRaisesRegex(ValueError, "outside"):
                package.check_binary(Path("Rubylight"))

    def test_signing_requires_runtime_and_timestamp_without_exceptions(self):
        target = Path("Rubylight.app")
        self.assertEqual(package.sign_command("-", target), ["codesign", "--force", "--sign", "-", str(target)])
        self.assertEqual(package.sign_command("Developer ID Application", target),
                         ["codesign", "--force", "--sign", "Developer ID Application",
                          "--options", "runtime", "--timestamp", str(target)])

    def test_project_identity_is_bound_to_the_certificate(self):
        fingerprint = "AB" * 20
        args = package.sign_command(fingerprint, Path("Rubylight.app"),
                                    self_signed=True, identifier=package.ID)
        requirement = args[args.index("-r") + 1]
        self.assertIn(f'identifier "{package.ID}"', requirement)
        self.assertIn(f'and certificate leaf = H"{fingerprint}"', requirement)
        for value in ("-", "", "Rubylight Host Signing"):
            with self.assertRaises(ValueError):
                package.sign_command(value, Path("Rubylight.app"), self_signed=True)

    def test_each_unsigned_build_has_a_separate_identifier(self):
        self.assertNotEqual(package.bundle_id("-"), package.ID)
        self.assertEqual(package.bundle_id("AB" * 20), package.ID)

    def test_notarization_staples_the_app_and_final_image(self):
        with tempfile.TemporaryDirectory() as work, patch.object(package, "run") as run:
            root = Path(work)
            app, archive, image = root / "Rubylight.app", root / "app.zip", root / "host.dmg"
            package.notarize(app, "profile", archive=archive)
            package.notarize(image, "profile")
            self.assertEqual([call.args for call in run.call_args_list], [
                ("xcrun", "notarytool", "submit", archive, "--keychain-profile", "profile", "--wait"),
                ("xcrun", "stapler", "staple", app),
                ("xcrun", "stapler", "validate", app),
                ("xcrun", "notarytool", "submit", image, "--keychain-profile", "profile", "--wait"),
                ("xcrun", "stapler", "staple", image),
                ("xcrun", "stapler", "validate", image),
            ])
