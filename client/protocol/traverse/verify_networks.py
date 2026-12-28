"""Verify SDK payloads in Windows and Android packages, including signed and promoted builds."""

import argparse
import hashlib
from pathlib import Path
import re
import struct
import zipfile

from build_networks import ROOT, TAGS
from libzt.build import REVISION


def check_inventory(library, binary, record, windows_arch):
    # The notice follows the payload through signing. Check the target against
    # the executable itself and the linked module inventory against the lock.
    if library.endswith(".dll"):
        platform, arch = "windows", windows_arch
        pe = int.from_bytes(binary[60:64], "little")
        machine = 0x8664 if arch == "amd64" else 0xAA64
        if binary[:2] != b"MZ" or binary[pe:pe+6] != b"PE\0\0" + struct.pack("<H", machine):
            raise ValueError(f"{library}: wrong Windows architecture")
    else:
        platform = "android"
        arch, machine = {"arm64-v8a": ("arm64", 183), "armeabi-v7a": ("arm", 40),
                         "x86": ("386", 3), "x86_64": ("amd64", 62)}[library.split("/")[-2]]
        if binary[:4] != b"\x7fELF" or binary[18:20] != struct.pack("<H", machine):
            raise ValueError(f"{library}: wrong Android architecture")

    sections = re.split(r"(?m)^--- (.+) ---$", record)
    licenses = set()
    for label, body in zip(sections[1::2], sections[2::2]):
        if not body.strip():
            raise ValueError(f"{library}: empty license {label}")
        licenses.add(label)
    if "rltsnet" in library:
        pins = set((ROOT / "tsnet/go.sum").read_text(encoding="utf-8").splitlines())
        head = record.partition("\n--- ")[0].splitlines()
        modules = [line for line in head if " h1:" in line]
        if (f"go1.27.5 {platform} {arch}" not in head or f"Build tags {TAGS}" not in head
                or not any(line.startswith("tailscale.com v1.106.8 ") for line in modules)):
            raise ValueError(f"{library}: unexpected tsnet build")
        # The pinned Go linker embeds one tab-separated dep record per linked
        # module. Compare the whole set, even on a promotion runner without Go.
        linked = [line.decode().replace("\t", " ") for line in
                  re.findall(rb"(?m)^dep\t([^\n]+)", binary)]
        # A Windows c-shared DLL can contain two copies of its build info.
        # Distinct versions or sums remain distinct, and the notice must list
        # each dependency exactly once.
        if sorted(modules) != sorted(set(linked)):
            raise ValueError(f"{library}: license inventory differs from linked modules")
        roots = {label.rpartition("/")[0] for label in licenses
                 if label.rpartition("/")[2].upper().startswith(("LICENSE", "LICENCE", "COPYING"))}
        if "go1.27.5" not in roots:
            raise ValueError(f"{library}: missing Go runtime license")
        for line in modules:
            if line not in pins or line.split()[0] not in roots:
                raise ValueError(f"{library}: missing module pin or license for {line}")
    else:
        for required_notice in (REVISION, "c53c6bd9c320ea839c525972d8afba448a58606e ext/ZeroTierOne",
                                "32708c0a8b140efb545cc35101ee5fdeca6d6489 ext/lwip",
                                "4fd612c9c72dfcd1db6618bd59c1a17d9f5b55f8 ext/lwip-contrib",
                                "Rubylight changes,", "Apache License", "Yann Collet",
                                "Cameron Desrochers", "Swedish Institute"):
            if required_notice not in record:
                raise ValueError(f"{library}: missing {required_notice}")


def required(package):
    if package in ("host", "windows"):
        base = "butterpollo-rust-release/" if package == "host" else ""
        for name in ("rltsnet.dll", "libzt-shared.dll"):
            yield base + name, base + name + ".notices.txt"
    elif package in ("apk", "aab"):
        base = "base/" if package == "aab" else ""
        for abi in ("arm64-v8a", "armeabi-v7a", "x86", "x86_64"):
            for name in ("librltsnet.so", "libzt.so"):
                yield (f"{base}lib/{abi}/{name}",
                       f"{base}assets/overlay-notices/{abi}/{name}.notices.txt")
    else:
        raise ValueError(f"Unknown package type: {package}")


def verify(package, path, windows_arch="amd64"):
    with zipfile.ZipFile(path) as archive:
        files = {}
        for entry in archive.infolist():
            name = entry.filename.replace("\\", "/")
            if name in files:
                raise ValueError(f"{path}: duplicate {name}")
            files[name] = entry
        for library, notices in required(package):
            for item in (library, notices):
                if item not in files or not files[item].file_size:
                    raise ValueError(f"{path}: missing or empty {item}")
            binary = archive.read(files[library])
            digest = hashlib.sha256(binary).hexdigest()
            name = library.rsplit("/", 1)[-1]
            record = archive.read(files[notices]).decode("utf-8").splitlines()
            if not record or record[0] != f"{name} SHA256 {digest}":
                raise ValueError(f"{path}: {notices} does not match {library}")
            if not any(line.startswith("--- ") for line in record):
                raise ValueError(f"{path}: no license inventory for {library}")
            check_inventory(library, binary, "\n".join(record), windows_arch)
            print(f"{library} matched {notices}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", choices=["host", "windows", "apk", "aab"])
    parser.add_argument("path", type=Path)
    parser.add_argument("--windows-arch", choices=("amd64", "arm64"), default="amd64")
    args = parser.parse_args()
    verify(args.package, args.path, args.windows_arch)
