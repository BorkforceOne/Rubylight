"""Offline publication tests using fixture assets and a disposable Git remote."""
import hashlib
import io
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import publish_homebrew as brew

TAG = "v8.2.1"
IMAGE = "rubylight-8.2.1-macos-arm64.dmg"


def digest(data):
    return hashlib.sha256(data).hexdigest()


class Publish(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.files = {IMAGE: b"mac disk image"}
        self.files[IMAGE + ".sha256"] = f"{digest(self.files[IMAGE])}  {IMAGE}\n".encode()

    def release(self, tag=None):
        return {"tagName": TAG, "isDraft": False, "isPrerelease": False,
                "assets": [{"name": name, "digest": "sha256:" + digest(data)}
                           for name, data in self.files.items()]}

    def download(self, cmd, check):
        self.assertEqual(cmd[:4], ["gh", "release", "download", TAG])
        for name, data in self.files.items():
            (Path(cmd[cmd.index("--dir") + 1]) / name).write_bytes(data)

    def test_dry_run_only_prints_verified_cask(self):
        with patch.object(brew, "published", self.release), patch.object(brew, "push") as push, \
                patch("subprocess.run", self.download), patch("sys.argv", ["publish", TAG, "--dry-run"]), \
                patch("sys.stdout", new_callable=io.StringIO) as output:
            brew.main()
            push.assert_not_called()
        cask = output.getvalue()
        self.assertTrue(cask.startswith('cask "rubylight" do'))
        self.assertIn(digest(self.files[IMAGE]), cask)
        self.assertIn("auto_updates true", cask)
        self.assertIn("depends_on macos: :ventura", cask)
        self.assertIn('uninstall quit: "io.github.ramazankara.rubylight"', cask)
        self.assertIn('zap launchctl: "io.github.ramazankara.rubylight"', cask)
        self.assertNotIn("delete:", cask)

    def test_unpublished_or_non_current_assets(self):
        for change in ({"isDraft": True}, {"isPrerelease": True}, {"assets": []},
                       {"assets": self.release()["assets"][:1]}):
            with self.subTest(change=change), patch.object(brew, "published", return_value=self.release() | change), \
                    self.assertRaises(ValueError):
                brew.render(TAG, self.root)
        with patch.object(brew, "published", side_effect=[self.release(), {"tagName": "v8.3.0"}]), \
                self.assertRaises(ValueError):
            brew.render(TAG, self.root)

    def test_both_asset_digests_and_sidecar_content_are_required(self):
        original = self.release()
        for name in self.files:
            with self.subTest(name=name), patch.object(brew, "published", return_value=original), \
                    patch("subprocess.run", self.download), patch.dict(self.files, {name: b"changed"}), \
                    self.assertRaisesRegex(ValueError, "digest mismatch"):
                brew.render(TAG, self.root)
        self.files[IMAGE + ".sha256"] = b"wrong checksum"
        with patch.object(brew, "published", self.release), patch("subprocess.run", self.download), \
                self.assertRaisesRegex(ValueError, "checksum does not match"):
            brew.render(TAG, self.root)

    def test_push_only_the_host_cask_and_allow_a_repeat(self):
        remote = self.root / "tap.git"
        seed = self.root / "seed"
        identity = {f"GIT_{role}_{key}": value for role in ("AUTHOR", "COMMITTER")
                    for key, value in (("NAME", "Test"), ("EMAIL", "test@example.invalid"))}
        with patch.dict(os.environ, identity), patch.object(brew, "TAP", str(remote)), \
                patch.object(brew, "published", self.release):
            subprocess.run(["git", "init", "-q", seed], check=True)
            (seed / "Casks").mkdir()
            (seed / "Casks/nightjar.rb").write_text("unchanged")
            subprocess.run(["git", "add", "Casks"], cwd=seed, check=True)
            subprocess.run(["git", "commit", "-qm", "seed"], cwd=seed, check=True)
            subprocess.run(["git", "clone", "-q", "--bare", seed, remote], check=True)
            for i in range(2):
                work = self.root / str(i)
                work.mkdir()
                brew.push(TAG, "test cask\n", work)
            changed = subprocess.check_output(["git", "diff", "--name-only", "HEAD^", "HEAD"],
                                              cwd=remote, text=True)
            self.assertEqual(changed.strip(), brew.CASK)
