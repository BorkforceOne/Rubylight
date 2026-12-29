"""Check the real Rollup output and installed backend in the archive users receive."""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from package_plugin import package


class PackageTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.directory = Path(temp.name)
        self.zip = self.directory / "first.zip"
        package(self.zip)

    def test_only_runtime_files_under_one_folder(self):
        with ZipFile(self.zip) as archive:
            files = ("plugin.json", "package.json", "README.md", "main.py", "dist/index.js",
                     "LICENSE", "THIRD_PARTY_LICENSES.txt", "py_modules/rubylight_decky/__init__.py",
                     "py_modules/rubylight_decky/console.py", "py_modules/rubylight_decky/service.py")
            self.assertEqual(archive.namelist(), sorted("Rubylight/" + name for name in files))
            self.assertEqual(archive.read("Rubylight/dist/index.js"), (ROOT / "dist/index.js").read_bytes())
            self.assertEqual(archive.read("Rubylight/LICENSE"), (ROOT.parents[1] / "LICENSE").read_bytes())
            licenses = archive.read("Rubylight/THIRD_PARTY_LICENSES.txt")
            for name in (b"@decky/api", b"react-icons"):
                self.assertIn(name, licenses)
            plugin = json.loads(archive.read("Rubylight/plugin.json"))
            self.assertEqual(plugin["flags"], [])
            self.assertEqual(plugin["api_version"], 1)
            self.assertEqual(plugin["name"], "Rubylight")

    def test_same_bytes_twice(self):
        again = self.directory / "second.zip"
        package(again)
        self.assertEqual(self.zip.read_bytes(), again.read_bytes())

    def test_manifest_and_lock_match(self):
        manifest = json.loads((ROOT / "package.json").read_bytes())
        lock = json.loads((ROOT / "package-lock.json").read_bytes())["packages"][""]
        for key in ("name", "version", "dependencies", "devDependencies", "engines", "license"):
            self.assertEqual(manifest[key], lock[key])

    def test_packaged_plugin_loads_without_shlex_or_xml_etree(self):
        with ZipFile(self.zip) as archive:
            archive.extractall(self.directory)
        script = """
import sys
sys.modules['shlex'] = None
sys.modules['xml.etree'] = None
import main
assert main.Plugin()
"""
        subprocess.run([sys.executable, "-c", script], cwd=self.directory / "Rubylight",
                       check=True, timeout=30)
