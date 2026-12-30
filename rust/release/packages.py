#!/usr/bin/env python3
"""Writes the Rubylight host's winget, Scoop, Chocolatey and Homebrew files from a release's SHA256SUMS.

  packages.py --version 8.1.0 --sha256sums SHA256SUMS --out packages

It only writes files; client/packaging/README.md says who submits them where. Nightjar's are made
by client/scripts/gen_packages.py, whose writers this uses.
"""

from __future__ import annotations

import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "client" / "scripts"))
from gen_packages import Release, arguments, folder, scoop, winget, write  # noqa: E402

REPOSITORY = "https://github.com/RamazanKara/Rubylight"
DOCS = f"{REPOSITORY}/blob/main/docs/getting-started.md"
# The first release whose setup knows --installed-by. An older one answers an unknown option with
# a window, which an unattended install never closes, and would replace another host unasked.
FIRST = (8, 1, 0)
SUMMARY = "Moonlight-compatible game-streaming host with virtual displays and controllers"
DESCRIPTION = (
    "Rubylight streams games and the desktop from a Windows PC to Moonlight-compatible apps such "
    "as Nightjar. It installs a Windows service, a firewall rule, a virtual display driver and a "
    "virtual gamepad driver, and needs an AMD, NVIDIA or Intel graphics card with a video encoder."
)
TAGS = ["game-streaming", "moonlight", "sunshine", "remote-play", "virtual-display", "hdr"]
# rust/setup/src/exit.rs; a test keeps both in step.
EXIT_CODES = {
    4: ("custom", f"{DOCS}#install-with-a-package-manager"),
    5: ("packageInUse", None),
    6: ("systemNotSupported", f"{DOCS}#before-you-start"),
    1223: ("cancelledByUser", None),
    3010: ("rebootRequiredToFinish", None),
}


def rubylight(release: Release, released: str) -> dict[str, str]:
    version = release.version
    if tuple(map(int, version.split("."))) < FIRST:
        raise ValueError(
            f"Rubylight {version} cannot be packaged: its setup does not know --installed-by "
            f"(since {'.'.join(map(str, FIRST))})"
        )
    setup = f"rubylight-setup-{version}.exe"
    portable = f"rubylight-{version}-windows-x64.zip"
    codes = []
    for code, (response, page) in EXIT_CODES.items():
        codes.append({"InstallerReturnCode": code, "ReturnResponse": response})
        if page:
            codes[-1]["ReturnResponseUrl"] = page
    files = winget(
        "RamazanKara.Rubylight",
        version,
        {
            "MinimumOSVersion": "10.0.0.0",
            "InstallerType": "exe",
            "Scope": "machine",
            "InstallModes": ["interactive", "silent"],
            "InstallerSwitches": {
                "Silent": "--quiet",
                "SilentWithProgress": "--quiet",
                "InstallLocation": '--install-dir "<INSTALLPATH>"',
                "Custom": "--installed-by winget",
            },
            "ExpectedReturnCodes": codes,
            "UpgradeBehavior": "install",
            "ElevationRequirement": "elevatesSelf",
            # The Apps entry kept its key when Butterpollo became Rubylight (setup's `register`).
            "ProductCode": "Butterpollo",
            "AppsAndFeaturesEntries": [
                {"DisplayName": "Rubylight", "Publisher": "Rubylight", "ProductCode": "Butterpollo"}
            ],
            "ReleaseDate": released,
            "Installers": [
                {
                    "Architecture": "x64",
                    "InstallerUrl": release.url(setup),
                    "InstallerSha256": release.sha256(setup).upper(),
                }
            ],
        },
        {
            "Publisher": "RamazanKara",
            "PublisherUrl": "https://github.com/RamazanKara",
            "PublisherSupportUrl": f"{REPOSITORY}/issues",
            "PackageName": "Rubylight",
            "PackageUrl": REPOSITORY,
            "License": "GPL-3.0-only",
            "LicenseUrl": f"{REPOSITORY}/blob/v{version}/LICENSE",
            "ShortDescription": SUMMARY,
            "Description": DESCRIPTION,
            "Moniker": "rubylight",
            "Tags": TAGS,
            "ReleaseNotesUrl": f"{REPOSITORY}/releases/tag/v{version}",
            "Documentations": [{"DocumentLabel": "Getting started", "DocumentUrl": DOCS}],
        },
    )
    files["scoop/rubylight.json"] = scoop(
        {
            "version": version,
            "description": "Moonlight-compatible game-streaming host (portable, without service and drivers)",
            "homepage": REPOSITORY,
            "license": "GPL-3.0-only",
            "notes": [
                "The portable copy streams a monitor. The service, virtual displays and virtual controllers need the installer from the release page.",
                "Settings are in %LOCALAPPDATA%\\ButterpolloRust\\config.",
            ],
            "architecture": {"64bit": {"url": release.url(portable), "hash": release.sha256(portable)}},
            "extract_dir": "butterpollo-rust-release",
            "shortcuts": [["Start Rubylight.exe", "Rubylight"]],
            "checkver": "github",
            "autoupdate": {
                "architecture": {"64bit": {"url": release.url(portable).replace(version, "$version")}},
                "hash": {"url": "$baseurl/SHA256SUMS"},
            },
        }
    )
    files |= folder(
        Path(__file__).with_name("packages") / "chocolatey",
        "chocolatey/rubylight",
        {
            "VERSION": version,
            "SUMMARY": SUMMARY,
            "DESCRIPTION": DESCRIPTION,
            "TAGS": " ".join(TAGS),
            "URL": release.url(setup),
            "SHA256": release.sha256(setup),
            "DOCS": DOCS,
        },
    )
    dmg = f"rubylight-{version}-macos-arm64.dmg"
    if dmg in release.digests:
        files["homebrew/Casks/rubylight.rb"] = homebrew(release)
    return files


def homebrew(release: Release) -> str:
    """The Mac disk image can be published separately from the other packages."""
    digest = release.sha256(f"rubylight-{release.version}-macos-arm64.dmg")
    return folder(ROOT / "packaging/macos/homebrew", "Casks",
                  {"VERSION": release.version, "SHA256": digest})["Casks/rubylight.rb"]


def main() -> None:
    args = arguments(__doc__.splitlines()[0])
    release = Release.read(args.version, args.sha256sums, REPOSITORY)
    write(rubylight(release, args.date.isoformat()), args.out)


if __name__ == "__main__":
    main()
