"""Check the mobile SDK build contract without Xcode."""

import hashlib
from pathlib import Path
import plistlib
import re
import tempfile
import unittest
from unittest.mock import patch

import apple_networks as apple


class AppleNetworksTest(unittest.TestCase):
    def test_resigned_app_requires_both_frameworks_on_the_same_team(self):
        target = apple.Target("iphoneos", "arm64", "16.0")
        with tempfile.TemporaryDirectory() as work:
            app = Path(work)
            (app / "Licenses").mkdir()
            for name in apple.PROVIDERS.values():
                folder = app / "Frameworks" / f"{name}.framework"
                folder.mkdir(parents=True)
                (folder / "Info.plist").write_bytes(plistlib.dumps({
                    "CFBundleExecutable": name, "CFBundlePackageType": "FMWK",
                    "CFBundleSupportedPlatforms": ["iPhoneOS"], "MinimumOSVersion": "16.0",
                }))
                (folder / name).write_bytes(b"signed")
                (app / "Licenses" / f"{name}.notices.txt").write_text("inventory")
            with (patch.object(apple, "check_binary"), patch.object(apple, "signing_team") as team,
                  patch("verify_networks.check_inventory") as inventory,
                  patch("verify_networks.check_payload") as payload):
                apple.verify(app, target)
                self.assertEqual(payload.call_count, 2)
                team.assert_not_called()
                team.return_value = "ABC"
                apple.verify(app, target, resigned=True)
                self.assertEqual(inventory.call_count, 2)
                team.side_effect = ["ABC", "ABC", "XYZ"]
                with self.assertRaisesRegex(ValueError, "signing team"):
                    apple.verify(app, target, resigned=True)

    def test_mobile_targets(self):
        for sdk, triple in (
            ("iphoneos", "arm64-apple-ios16.0"),
            ("iphonesimulator", "arm64-apple-ios16.0-simulator"),
            ("appletvos", "arm64-apple-tvos16.0"),
            ("appletvsimulator", "arm64-apple-tvos16.0-simulator"),
        ):
            self.assertEqual(apple.Target(sdk, "arm64", "16.0").triple, triple)
            if sdk.endswith("simulator"):
                intel = apple.Target(sdk, "x86_64", "16.0")
                self.assertEqual(intel.triple, triple.replace("arm64", "x86_64"))
            else:
                with self.assertRaises(ValueError):
                    apple.Target(sdk, "x86_64", "16.0")
        with self.assertRaises(ValueError):
            apple.Target("iphoneos", "arm64", "16.0-simulator")

    def test_all_rust_imports_are_exercised(self):
        overlay = apple.ROOT / "src/overlay"
        ts = (overlay / "tailscale.rs").read_text(encoding="utf-8")
        zt = (overlay / "zerotier.rs").read_text(encoding="utf-8")
        symbols = {
            "rltsnet": re.findall(r'lib\.get\(b"(\w+)"\)', ts),
            "zt": re.findall(r'(?m)^    (\w+)\(', zt.split("api! {")[1].split("}")[0]),
        }
        for name, imports in symbols.items():
            self.assertCountEqual(apple.EXPORTS[name], imports)
            source = apple.smoke_source([name])
            self.assertIn(f"Frameworks/{name}.framework/{name}", source)
            for symbol in imports:
                self.assertIn(f'"{symbol}"', source)

    def test_macho_metadata_and_exports(self):
        target = apple.Target("appletvsimulator", "arm64", "17.0")
        expected = ["arm64", "    platform TVOSSIMULATOR\n    minos 17.0.0",
                    "zt:\n  @rpath/zt.framework/zt (compatibility version 0.0.0)\n  /usr/lib/libc++.1.dylib",
                    "\n".join("_" + symbol for symbol in apple.EXPORTS["zt"])]
        with patch.object(apple, "output", side_effect=expected):
            apple.check_binary(Path("zt"), target)
        for index, value in (
            (0, "x86_64"), (1, "platform TVOS\nminos 17.0"), (1, "platform TVOSSIMULATOR\nminos 17.1"),
            (2, "zt:\n  /tmp/libzt.dylib"), (2, expected[2] + "\n  /tmp/libfoo.dylib"),
            (3, expected[3].replace("_rubylight_zt_idle", "")),
        ):
            invalid = expected.copy()
            invalid[index] = value
            with patch.object(apple, "output", side_effect=invalid), self.assertRaises(ValueError):
                apple.check_binary(Path("zt"), target)

    def test_cgo_uses_tv_sdk_for_compile_and_link(self):
        target = apple.Target("appletvsimulator", "x86_64", "17.0")
        root = "/Xcode/AppleTVSimulator.sdk"
        with patch.object(apple, "prepare_go"), patch.object(apple.subprocess, "run") as run:
            _, env = apple.build_tsnet(Path("."), target, root)
        self.assertEqual((env["GOOS"], env["GOARCH"]), ("ios", "amd64"))
        for key in ("CGO_CFLAGS", "CGO_LDFLAGS"):
            self.assertEqual(env[key], f"-target {target.triple} -isysroot {root}")
        self.assertIn("-buildmode=c-archive", run.call_args.args[0])

    def test_independent_simulator_proof(self):
        target = apple.Target("iphonesimulator", "arm64", "16.0")
        with tempfile.TemporaryDirectory() as temp, patch.object(apple, "output", return_value="sdk"), \
                patch.object(apple, "framework") as framework, patch.object(apple.subprocess, "run") as run, \
                patch.object(apple, "sign"), patch.object(apple, "check_binary"):
            apple.stage(Path(temp), target, "zerotier")
            self.assertEqual([call.args[-1] for call in framework.call_args_list], ["zt"])
            source = run.call_args.kwargs["input"]
            self.assertIn("rubylight_zt_idle", source)
            self.assertNotIn("rltsnet", source)

    def test_device_framework_notice_follows_signing(self):
        def fake_build(work, target, sysroot):
            (work / "libzt").mkdir()
            (work / "libzt/REVISIONS").write_text("revisions\n", encoding="utf-8")
            return [work / "zt.a"]

        def fake_link(args, **kwargs):
            Path(args[args.index("-o") + 1]).write_bytes(b"unsigned")

        def fake_sign(folder):
            (folder / "zt").write_bytes(b"signed")

        with tempfile.TemporaryDirectory() as temp, patch.object(apple, "output", return_value="sdk"), \
                patch.object(apple, "build_zt", fake_build), patch.object(apple.libzt, "write_licenses"), \
                patch.object(apple.subprocess, "run", fake_link), patch.object(apple, "sign", fake_sign), \
                patch.object(apple, "check_binary"):
            dest = Path(temp)
            apple.stage(dest, apple.Target("appletvos", "arm64", "17.0"), "zerotier")
            self.assertFalse((dest / "network-smoke").exists())
            info = plistlib.loads((dest / "Frameworks/zt.framework/Info.plist").read_bytes())
            self.assertEqual(info["CFBundleSupportedPlatforms"], ["AppleTVOS"])
            self.assertEqual(info["CFBundleExecutable"], "zt")
            notice = (dest / "Licenses/zt.notices.txt").read_text(encoding="utf-8")
            self.assertEqual(notice.splitlines()[0], "zt SHA256 " + hashlib.sha256(b"signed").hexdigest())
            self.assertIn(apple.libzt.REVISION, notice)


if __name__ == "__main__":
    unittest.main()
