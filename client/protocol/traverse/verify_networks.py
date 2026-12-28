"""Verify SDK payloads in unsigned Windows zips and signed Android releases."""

import argparse
import hashlib
from pathlib import Path
import zipfile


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


def verify(package, path):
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
            digest = hashlib.sha256(archive.read(files[library])).hexdigest()
            name = library.rsplit("/", 1)[-1]
            record = archive.read(files[notices]).decode("utf-8").splitlines()
            if not record or record[0] != f"{name} SHA256 {digest}":
                raise ValueError(f"{path}: {notices} does not match {library}")
            if not any(line.startswith("--- ") for line in record):
                raise ValueError(f"{path}: no license inventory for {library}")
            print(f"{library} matched {notices}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", choices=["host", "windows", "apk", "aab"])
    parser.add_argument("path", type=Path)
    args = parser.parse_args()
    verify(args.package, args.path)
