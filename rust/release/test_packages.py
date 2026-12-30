"""Tests for packages.py. Rubylight 8.0.1's real file list stands in for a later release's: 8.0.1
itself cannot be packaged, as its setup does not know --installed-by."""

import json
import re
import unittest
from pathlib import Path
from xml.etree import ElementTree

import packages

HERE = Path(__file__).resolve().parent
SUMS = HERE / "fixtures" / "SHA256SUMS-8.0.1.txt"
SETUP = HERE.parent / "setup" / "src"
VERSION = ".".join(map(str, packages.FIRST))
WINGET = f"winget/manifests/r/RamazanKara/Rubylight/{VERSION}/RamazanKara.Rubylight.installer.yaml"


def published():
    return packages.Release.read("8.0.1", SUMS, packages.REPOSITORY).digests


def rendered():
    later = {name.replace("8.0.1", VERSION): digest for name, digest in published().items()}
    return packages.rubylight(packages.Release(VERSION, later, packages.REPOSITORY), "2026-12-21"), later


class PackagesTest(unittest.TestCase):
    def test_homebrew_only_when_the_mac_image_is_in_the_checksums(self):
        files, digests = rendered()
        cask = "homebrew/Casks/rubylight.rb"
        self.assertNotIn(cask, files)
        digests[f"rubylight-{VERSION}-macos-arm64.dmg"] = "ab" * 32
        files = packages.rubylight(packages.Release(VERSION, digests, packages.REPOSITORY), "2026-12-21")
        self.assertIn("ab" * 32, files[cask])
        self.assertIn(f'version "{VERSION}"', files[cask])

    def test_a_setup_without_the_option_is_not_packaged(self):
        with self.assertRaisesRegex(ValueError, "--installed-by"):
            packages.rubylight(packages.Release("8.0.1", published(), packages.REPOSITORY), "2026-12-21")

    def test_every_address_is_a_published_file_with_its_own_checksum(self):
        files, digests = rendered()
        for name in (WINGET, "scoop/rubylight.json", "chocolatey/rubylight/tools/chocolateyinstall.ps1"):
            found = re.search(r"releases/download/v[0-9.]+/([^\"'\s]+)", files[name])
            digest = re.compile(r"\b[0-9a-fA-F]{64}\b").search(files[name], found.end())
            self.assertEqual(digests[found.group(1)], digest.group().lower(), name)

    def test_setup_knows_every_option_and_exit_code_the_packages_use(self):
        files, _ = rendered()
        parser = (SETUP / "main.rs").read_text(encoding="utf-8").split("const USAGE", 1)[0]
        for name, text in files.items():
            if name.endswith((".ps1", ".installer.yaml")):
                for option in re.findall(r"(?<![\w-])--[a-z][a-z-]+", text):
                    if option != "--params":
                        self.assertIn(f'"{option}"', parser, f"{name}: {option}")
        codes = (SETUP / "exit.rs").read_text(encoding="utf-8")
        own = {int(code) for code in re.findall(r"pub const [A-Z_]+: i32 = (\d+);", codes)}
        self.assertEqual(own, set(packages.EXIT_CODES) - {1223, 3010})
        install = files["chocolatey/rubylight/tools/chocolateyinstall.ps1"]
        self.assertEqual(own, {int(code) for code in re.findall(r"^    '(\d+)' \{", install, re.M)})

    def test_the_apps_entry_is_the_one_setup_writes(self):
        files, _ = rendered()
        register = (SETUP / "install" / "staging.rs").read_text(encoding="utf-8")
        self.assertIn('ProductCode: "Butterpollo"', files[WINGET])
        self.assertIn('{UNINSTALL}\\\\Butterpollo', register)
        self.assertIn('("DisplayName", Value::Text("Rubylight"))', register)

    def test_a_package_never_replaces_a_host_or_ends_a_stream_by_default(self):
        files, _ = rendered()
        self.assertNotIn("--replace-host", files[WINGET])
        for text in files.values():
            self.assertNotIn("--end-streams", text)
        install = files["chocolatey/rubylight/tools/chocolateyinstall.ps1"]
        self.assertIn("$silentArgs = '--quiet --installed-by chocolatey'\n", install)

    def test_metadata_is_well_formed(self):
        files, _ = rendered()
        ElementTree.fromstring(files["chocolatey/rubylight/rubylight.nuspec"])
        manifest = json.loads(files["scoop/rubylight.json"])
        self.assertEqual("butterpollo-rust-release", manifest["extract_dir"])
        # The page an exit code opens has to have that section.
        guide = (HERE.parents[1] / "docs" / "getting-started.md").read_text(encoding="utf-8")
        self.assertIn("### Install with a package manager\n", guide)


if __name__ == "__main__":
    unittest.main()
