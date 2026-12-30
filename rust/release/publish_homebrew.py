#!/usr/bin/env python3
"""Verify the latest published Mac release and update only Rubylight in the shared tap."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile

import packages

REPO = "RamazanKara/Rubylight"
TAP = "https://github.com/RamazanKara/homebrew-tap.git"
CASK = "Casks/rubylight.rb"


def published(tag=None):
    cmd = ["gh", "release", "view"]
    if tag:
        cmd.append(tag)
    return json.loads(subprocess.check_output(
        [*cmd, "--repo", REPO, "--json", "tagName,isDraft,isPrerelease,assets"]))


def stable(tag):
    release = published(tag)
    if (release["isDraft"] or release["isPrerelease"] or release["tagName"] != tag
            or published()["tagName"] != tag):
        raise ValueError(f"{tag} is not the latest stable release")
    return {asset["name"]: asset.get("digest") for asset in release["assets"]}


def render(tag, work):
    """The cask, and GitHub's digest of each file it was verified against."""
    version = tag.removeprefix("v")
    name = f"rubylight-{version}-macos-arm64.dmg"
    sidecar = name + ".sha256"
    assets = stable(tag)
    if not assets.get(name) or not assets.get(sidecar):
        raise ValueError("Missing Mac disk image, checksum or GitHub asset digest")
    subprocess.run(["gh", "release", "download", tag, "--repo", REPO, "--dir", work,
                    "--pattern", name, "--pattern", sidecar], check=True)
    digests = {}
    for filename in (name, sidecar):
        with (work / filename).open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        if assets[filename] != "sha256:" + digest:
            raise ValueError(f"GitHub digest mismatch for {filename}")
        digests[filename] = digest
    if (work / sidecar).read_text().split() != [digests[name], name]:
        raise ValueError("The published checksum does not match the disk image")
    return (packages.homebrew(packages.Release(version, digests, packages.REPOSITORY)),
            {filename: assets[filename] for filename in digests})


def push(tag, text, verified, work):
    # Use the release person's gh login without writing credentials to the checkout.
    git = ["git", "-c", "credential.helper=", "-c", "credential.helper=!gh auth git-credential"]
    tap = work / "tap"
    subprocess.run([*git, "clone", "--quiet", "--depth=1", TAP, tap], check=True)
    path = tap / CASK
    if path.resolve() != path:
        raise ValueError("Refusing to write through a symlink in the tap")
    if path.exists() and path.read_text() == text:
        return
    path.parent.mkdir(exist_ok=True)
    path.write_text(text)
    subprocess.run([*git, "add", "--", CASK], cwd=tap, check=True)
    subprocess.run([*git, "commit", "-m", f"Update Rubylight to {tag}", "--", CASK], cwd=tap, check=True)
    # Release files can be replaced or deleted under the same tag since they were verified.
    current = stable(tag)
    if any(current.get(name) != digest for name, digest in verified.items()):
        raise ValueError("The release's files changed since they were verified")
    subprocess.run([*git, "push", "origin", "HEAD"], cwd=tap, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tag", help="published tag, for example v8.2.1")
    parser.add_argument("--dry-run", action="store_true", help="print the verified cask without touching the tap")
    args = parser.parse_args()
    try:
        version = args.tag.removeprefix("v")
        packages.Release(version, {}, packages.REPOSITORY)
        if args.tag != "v" + version:
            raise ValueError("Use the release tag with its v prefix")
        with tempfile.TemporaryDirectory() as tmp:
            work = Path(tmp).resolve()
            text, verified = render(args.tag, work)
            if args.dry_run:
                print(text, end="")
            else:
                push(args.tag, text, verified, work)
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
