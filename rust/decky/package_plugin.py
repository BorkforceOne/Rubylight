#!/usr/bin/env python3
"""Bundle the Rubylight Quick Access panel in Decky's single-folder ZIP format."""

import json
from pathlib import Path
from zipfile import ZipFile, ZipInfo

SOURCE = Path(__file__).resolve().parent
ASSET = SOURCE / "out/rubylight-decky.zip"


def licenses() -> bytes:
    parts = ["dist/index.js contains code or icons from these packages."]
    for name in ("@decky/api", "react-icons"):
        package = SOURCE / "node_modules" / name
        meta = json.loads((package / "package.json").read_text(encoding="utf-8"))
        parts.append(f"{name} {meta['version']} ({meta['license']})")
        parts.append((package / "LICENSE").read_text(encoding="utf-8").strip())
    return ("\n\n".join(parts) + "\n").encode()


def package(out: Path) -> None:
    files = {"LICENSE": (SOURCE.parents[1] / "LICENSE").read_bytes(),
             "THIRD_PARTY_LICENSES.txt": licenses()}
    for name in ("plugin.json", "package.json", "README.md", "main.py", "dist/index.js",
                 "py_modules/rubylight_decky/__init__.py", "py_modules/rubylight_decky/console.py",
                 "py_modules/rubylight_decky/service.py"):
        files[name] = (SOURCE / name).read_bytes()
    out.parent.mkdir(parents=True, exist_ok=True)
    with ZipFile(out, "w") as archive:
        for name, content in sorted(files.items()):
            # Stored, fixed epoch and Unix mode, independent of umask and checkout time.
            entry = ZipInfo(f"Rubylight/{name}", (2010, 1, 1, 0, 0, 0))
            entry.create_system = 3
            entry.external_attr = 0o100644 << 16
            archive.writestr(entry, content)


if __name__ == "__main__":
    package(ASSET)
    print(ASSET)
