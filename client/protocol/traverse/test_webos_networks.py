"""Exercise the TV SDK build and loader commands without Zig or a TV."""

from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from build_networks import TAGS
import webos_networks


class WebosNetworksTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.app = Path(temp.name).resolve() / "TV app"
        self.sysroot = self.app.parent / "armel"
        loader = self.sysroot / "lib/ld-linux.so.3"
        loader.parent.mkdir(parents=True)
        loader.touch()

    def test_both_compilers_match_the_tv_abi(self):
        def capture(output, *, toolchain, go_env, tags, ldflags):
            target = "-target arm-linux-gnueabi.2.24 -mcpu=cortex_a9"
            self.assertEqual(go_env, dict(GOOS="linux", GOARCH="arm", GOARM="7", CC=f"zig cc {target}"))
            self.assertEqual(tags, TAGS + ",netgo")
            self.assertIn("-Wl,-soname,librltsnet.so", ldflags)
            cmake = toolchain.read_text(encoding="utf-8")
            self.assertIn(f"zig cc {target}", cmake)
            self.assertIn(f"zig c++ {target}", cmake)
            self.assertIn("-Wl,-z,defs", cmake)

        with patch.object(webos_networks, "stage", side_effect=capture) as stage:
            webos_networks.build(self.app)
        stage.assert_called_once()
        self.assertFalse(stage.call_args.kwargs["toolchain"].exists())

    def test_runs_packaged_program_and_propagates_failure(self):
        with patch("shutil.which", side_effect=[None, "qemu-arm-static"]), patch("subprocess.run") as run:
            run.side_effect = subprocess.CalledProcessError(1, "qemu-arm-static")
            with self.assertRaises(subprocess.CalledProcessError):
                webos_networks.check_load(self.app, self.sysroot)
        run.assert_called_once_with(["qemu-arm-static", "-cpu", "cortex-a9", "-L", self.sysroot,
                                     self.app / "nightjar", "--check-private-networks"],
                                    cwd=self.app, check=True, timeout=90)

    def test_missing_loader_or_emulator_fails_the_check(self):
        with self.assertRaisesRegex(ValueError, "loader"):
            webos_networks.check_load(self.app, self.app.parent)
        with patch("shutil.which", return_value=None), self.assertRaisesRegex(FileNotFoundError, "qemu"):
            webos_networks.check_load(self.app, self.sysroot)


if __name__ == "__main__":
    unittest.main()
