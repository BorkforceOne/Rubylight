"""Offline tests for the native discovery example, including Nightjar's wire fixtures."""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TOOLS = Path(__file__).resolve().parent
sys.path.insert(0, str(TOOLS))
import native_discovery as demo  # noqa: E402

CASES = TOOLS.parent / "client/protocol/client/tests/fixtures/files/files-capabilities.txt"
PAIRED = """<root status_code="200">
    <PairStatus>1</PairStatus><NativeApiVersion>2</NativeApiVersion>
</root>"""
LIBRARY = {
    "api_version": 1,
    "host": {"name": "Example", "version": "9", "unique_id": "example"},
    "features": ["library", "future.feature"],
    "permissions": {"list": False, "view": True, "launch": True, "host_control": True},
    "future_field": 42,
}


class NativeDiscovery(unittest.TestCase):
    def test_file_download_matches_the_shared_client_cases(self):
        messages = {
            "supported": "available to this device",
            "file_permission": "lacks file_download",
            "never": "does not offer files.download",
            "unknown": "Supply the /api/native/v1/capabilities reply",
            "pair": "Paired HTTPS required",
        }
        for line in CASES.read_text(encoding="utf-8").splitlines():
            if not line or line.startswith("#"):
                continue
            _, expected, body, xml = line.split("|", 3)
            with self.subTest(case=line):
                read = None if body == "-" else lambda body=body: body
                if expected == "invalid":
                    with self.assertRaises(ValueError):
                        demo.discover(xml, read)
                elif "<NativeApiVersion>" not in xml:
                    # The example skips native calls without identifying the host family.
                    self.assertIn("No native API advertised", demo.discover(xml, read))
                else:
                    self.assertIn(messages[expected], demo.discover(xml, read))

    def test_unavailable_api_never_reads_a_capabilities_file(self):
        for xml in (
            '<root status_code="200"/>',
            PAIRED.replace(">2<", ">0<"),
            PAIRED.replace(">1<", ">0<"),
            PAIRED.replace("<PairStatus>1</PairStatus>", ""),
        ):
            demo.discover(xml, self.fail)

    def test_invalid_serverinfo_never_enables_discovery(self):
        for xml in (PAIRED.replace("200", "403"), PAIRED.replace(">2<", ">bad<")):
            with self.assertRaises(ValueError):
                demo.discover(xml, self.fail)

    def test_v1_requires_an_integer_api_version_of_one(self):
        for wrong in (True, 1.0, 2):
            with self.assertRaises(ValueError):
                demo.parse_capabilities(json.dumps(dict(LIBRARY, api_version=wrong)))

    def test_command_with_examples_and_saved_replies(self):
        def run(*args):
            return subprocess.run(
                [sys.executable, "-I", demo.__file__, *args], capture_output=True, text=True
            )

        result = run()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("files.download is available", result.stdout)
        self.assertIn("Host does not offer files.download", result.stdout)
        with tempfile.TemporaryDirectory() as folder:
            xml = Path(folder) / "serverinfo.xml"
            body = Path(folder) / "capabilities.json"
            xml.write_text(PAIRED, encoding="utf-8")
            body.write_text(json.dumps(LIBRARY), encoding="utf-8")
            result = run("--feature", "library", xml, body)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn("lacks list", result.stdout)
            body.write_text("invalid", encoding="utf-8")
            result = run(xml, body)
            self.assertEqual(result.returncode, 2)
            self.assertNotIn("Traceback", result.stderr)
            xml.write_text('<root status_code="200"/>', encoding="utf-8")
            self.assertIn("classic app list", run(xml, body).stdout)


if __name__ == "__main__":
    unittest.main()
