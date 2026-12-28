"""Verify final package handling without signing or loading binaries."""

import hashlib
from pathlib import Path
import tempfile
import unittest
from zipfile import ZipFile

from verify_networks import ROOT, TAGS, check_inventory, verify


class NetworkPayloadTest(unittest.TestCase):
    def setUp(self):
        pin = next(line for line in (ROOT / "tsnet/go.sum").read_text().splitlines()
                   if line.startswith("tailscale.com v1.106.8 "))
        self.inventory = (f"go1.27.5 windows amd64\nBuild tags {TAGS}\n{pin}\n"
                          "\n--- tailscale.com/LICENSE ---\nfixture license text\n"
                          "--- go1.27.5/LICENSE ---\nGo license text\n")
        linked = pin.replace(" ", "\t").encode()
        self.pe = b"MZ" + bytes(58) + b"\x40\0\0\0PE\0\0\x64\x86" + b"\ndep\t" + linked + b"\nsignature"

    def test_wrong_abi_or_missing_license(self):
        check_inventory("rltsnet.dll", self.pe, self.inventory, "amd64")
        check_inventory("rltsnet.dll", self.pe + self.pe, self.inventory, "amd64")
        with self.assertRaisesRegex(ValueError, "architecture"):
            check_inventory("rltsnet.dll", self.pe, self.inventory, "arm64")
        for broken in (self.inventory.replace("h1:", "h1:a"), self.inventory.split("---")[0],
                       self.inventory.replace("tailscale.com/LICENSE", "tailscale.com/sub/LICENSE"),
                       self.inventory.replace("go1.27.5/LICENSE", "go1.27.5/PATENTS")):
            with self.assertRaisesRegex(ValueError, "license"):
                check_inventory("rltsnet.dll", self.pe, broken, "amd64")
        with self.assertRaisesRegex(ValueError, "empty license"):
            check_inventory("rltsnet.dll", self.pe, self.inventory.replace("fixture license text", ""), "amd64")
        with self.assertRaisesRegex(ValueError, "linked modules"):
            check_inventory("rltsnet.dll", self.pe + b"\ndep\tmissing\tv1\th1:other\n", self.inventory, "amd64")
        with self.assertRaisesRegex(ValueError, "missing"):
            check_inventory("libzt-shared.dll", self.pe, "--- LICENSE", "amd64")

    def test_signature_changes_need_a_new_digest(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "nightjar.zip"
            digest = hashlib.sha256(self.pe).hexdigest()
            for header, error in [(f"Unsigned rltsnet.dll SHA256 {digest}", "does not match"),
                                  (f"rltsnet.dll SHA256 {digest}", "missing or empty libzt")]:
                with ZipFile(path, "w") as archive:
                    archive.writestr("rltsnet.dll", self.pe)
                    archive.writestr("rltsnet.dll.notices.txt", f"{header}\n{self.inventory}")
                with self.assertRaisesRegex(ValueError, error):
                    verify("windows", path)


if __name__ == "__main__":
    unittest.main()
