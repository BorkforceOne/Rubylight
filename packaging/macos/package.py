"""Assemble the host app and disk image. Run on an Apple silicon Mac."""
import argparse
import hashlib
import importlib
import os
from pathlib import Path
import plistlib
import re
import shutil
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
sys.path.insert(0, str(ROOT / "client/protocol/desktop"))
desktop = importlib.import_module("package-macos")
ID = "io.github.ramazankara.rubylight"
MINIMUM = "13.0"  # ScreenCaptureKit audio, SMAppService


def run(*args):
    subprocess.run(args, check=True)


def bundle_id(identity):
    return ID if identity != "-" else ID + ".development"


def info(version, identifier=ID):
    if not re.fullmatch(r"[0-9]+(?:\.[0-9]+){2}(?:-[a-zA-Z0-9.-]+)?", version):
        raise ValueError("Expected the release version without v")
    return dict(CFBundleExecutable="Rubylight", CFBundleName="Rubylight",
                CFBundlePackageType="APPL", CFBundleIdentifier=identifier, LSUIElement=True,
                CFBundleIconFile="Rubylight.icns", CFBundleShortVersionString=version,
                CFBundleVersion=version.split("-")[0], LSMinimumSystemVersion=MINIMUM,
                NSBonjourServices=["_nvstream._tcp"],
                NSLocalNetworkUsageDescription="Let your devices find and stream from this Mac.",
                NSScreenCaptureUsageDescription="Stream the picture and sound to your paired devices.")


def sign_command(identity, target, *, self_signed=False, identifier=None):
    if not self_signed:
        return desktop.codesign_command(identity, target)
    if not re.fullmatch(r"[A-F0-9]{40}", identity):
        raise ValueError("A stable certificate fingerprint is required")
    command = ["codesign", "--force", "--sign", identity, "--timestamp=none"]
    if identifier:
        requirement = f'designated => identifier "{identifier}" and certificate leaf = H"{identity}"'
        command += ["--identifier", identifier, "-r", "=" + requirement]
    return [*command, str(target)]


def notarize(target, profile, *, archive=None):
    run("xcrun", "notarytool", "submit", archive or target, "--keychain-profile", profile, "--wait")
    run("xcrun", "stapler", "staple", target)
    run("xcrun", "stapler", "validate", target)


def check_binary(path):
    run("lipo", "-verify_arch", "arm64", path)
    if desktop.minimum_version(path) > (13, 0, 0):
        raise ValueError(f"{path} requires a newer macOS than {MINIMUM}")
    for name in desktop.dependencies(path):
        if not name.startswith(("/usr/lib/", "/System/Library/", "@executable_path/../Frameworks/", "@loader_path/")):
            raise ValueError(f"{path} links outside the bundle: {name}")


def build(args, work):
    app = work / "Rubylight.app"
    contents = app / "Contents"
    mac, resources, frameworks, agents = [contents / part for part in
                                          ("MacOS", "Resources", "Frameworks", "Library/LaunchAgents")]
    for folder in (mac, resources, frameworks, agents):
        folder.mkdir(parents=True)
    identifier = bundle_id(args.identity)
    (contents / "Info.plist").write_bytes(plistlib.dumps(info(args.version, identifier)))
    (agents / f"{identifier}.plist").write_bytes(plistlib.dumps(dict(
        Label=identifier, BundleProgram="Contents/MacOS/Rubylight", ProgramArguments=["Rubylight", "--background"],
        RunAtLoad=True, LimitLoadToSessionType="Aqua")))
    web = ROOT / "rust/web/dist"
    if (web / ".rubylight-target").read_text().strip() != "macos":
        raise ValueError("Build the console with RUBYLIGHT_TARGET=macos")
    shutil.copytree(web, resources / "web")
    if args.profile and os.environ.get("MACOS_TRANSITION_SIGNATURE"):
        import base64
        proof = base64.b64decode(os.environ["MACOS_TRANSITION_SIGNATURE"], validate=True)
        (resources / "DeveloperID.sig").write_bytes(proof)
    for path in [ROOT / "LICENSE", ROOT / "NOTICE", ROOT / "rust/THIRD_PARTY.md", args.prefix / "COPYING"]:
        shutil.copyfile(path, resources / ("Opus-COPYING" if path.name == "COPYING" else path.name))
    for size in (16, 32, 64, 128, 256, 512, 1024):
        run("sips", "-z", str(size), str(size), ROOT / "www/public/icon-512.png", "--out", work / f"{size}.png")
    desktop.build_icns(work, resources / "Rubylight.icns", work)
    host = mac / "rubylight-host"
    shutil.copy2(args.binary, host)
    host.chmod(0o755)
    launcher = mac / "Rubylight"
    run("xcrun", "swiftc", "-O", "-target", f"arm64-apple-macosx{MINIMUM}",
        *sorted(HERE.glob("*.swift")), "-o", launcher)
    desktop.bundle_libraries(host, frameworks, args.prefix)
    # Opus is loaded with dlopen rather than linked into the host.
    desktop.add_library(args.prefix / "lib/libopus.0.dylib", frameworks)
    for binary in [*sorted(frameworks.iterdir()), host, launcher]:
        check_binary(binary)
        if binary != launcher:
            run(*sign_command(args.identity, binary, self_signed=args.self_signed,
                              identifier=identifier + ".host" if binary == host else None))
    run(*sign_command(args.identity, app, self_signed=args.self_signed, identifier=identifier))
    run("codesign", "--verify", "--deep", "--strict", app)
    if args.identity != "-" and not args.self_signed:
        run("codesign", "--verify", "-R", '=anchor apple generic and certificate leaf[field.1.2.840.113635.100.6.1.13] exists', app)
    if args.profile:
        archive = work / "app.zip"
        run("ditto", "-c", "-k", "--keepParent", app, archive)
        notarize(app, args.profile, archive=archive)
        run("spctl", "--assess", "--type", "execute", app)
    dmg = args.out / f"rubylight-{args.version}-macos-arm64.dmg"
    desktop.create_dmg(app, dmg, volume_name="Rubylight",
                       readme=None if args.profile else HERE / "Read Me First.txt")
    if args.identity != "-" and not args.self_signed:
        run("codesign", "--force", "--sign", args.identity, "--timestamp", dmg)
        run("codesign", "--verify", dmg)
    if args.profile:
        notarize(dmg, args.profile)
    with dmg.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    dmg.with_suffix(".dmg.sha256").write_text(f"{digest}  {dmg.name}\n")
    if args.keep_app:
        run("ditto", app, args.out / app.name)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--prefix", required=True, type=Path)
    parser.add_argument("--version", required=True)
    parser.add_argument("--out", type=Path, default=Path("dist"))
    parser.add_argument("--identity", default="-")
    parser.add_argument("--self-signed", action="store_true")
    parser.add_argument("--profile", help="notarytool keychain profile")
    parser.add_argument("--keep-app", action="store_true")
    args = parser.parse_args()
    args.prefix = args.prefix.resolve()
    args.out = args.out.resolve()
    if args.self_signed and (args.profile or args.identity == "-"):
        parser.error("Self-signed releases require a stable certificate and cannot be notarized")
    if args.profile and args.identity == "-":
        parser.error("Notarization requires a Developer ID Application certificate")
    args.out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=args.out) as temp:
        build(args, Path(temp))


if __name__ == "__main__":
    main()
