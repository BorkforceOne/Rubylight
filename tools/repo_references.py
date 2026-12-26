"""Find tracked Rubylight and Nightjar repository references before an organization move.

Counts are matching lines in the working tree. Groups are review hints. Preserve
credits and historical records. This offline inventory never rewrites files.
"""

import argparse
from collections import Counter
import json
from pathlib import Path, PurePosixPath
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
GROUPS = ("workflows", "delivery", "code", "docs", "tests", "history", "credits")
PROJECT = re.compile(r"(?<![\w.-])ramazankara(?:\.github\.io)?/(rubylight|nightjar)(?:\.git)?(?![\w-]|\.\w)")
# Dynamic API paths, owner checks, release-note parsers and the Pages origin.
TEMPLATE = re.compile(r"""(?<![\w.-])ramazankara(?:\.github\.io/?["']|/(?:\{repo(?:sitory)?\}|\(|\)\?nightjar))""", re.I)
PREFIX = re.compile(r"""starts_?with\(["'](?:https://github\.com/)?ramazankara/["']""", re.I)
WORKFLOW_OWNER = re.compile(r"""^\s*owner:\s*["']?ramazankara["']?\s*(?:#.*)?$""", re.I)


def targets(path, text):
    # URL assertions in JavaScript regular expressions escape the path separators.
    text = text.replace(r"\/", "/")
    projects = set(PROJECT.findall(text.lower()))
    if TEMPLATE.search(text) or PREFIX.search(text) or (".github/" in path and WORKFLOW_OWNER.match(text)):
        projects.add("owner")
    return sorted(projects)


def group(path, text):
    file = PurePosixPath(path)
    name = file.name
    if name.startswith(("RELEASE_NOTES", "CHANGELOG")) or (name.endswith(".metainfo.xml") and "/releases/tag/v" in text):
        return "history"
    if name.startswith(("NOTICE", "LICENSE", "THIRD_PARTY")) or file.suffix == ".patch" or (
        text.lstrip().startswith(("//", "*", "# (", "(https://")) and
        re.search(r"modified|adapted|copyright|github\.com/RamazanKara/(?:Rubylight|nightjar)[>,)]", text, re.I)
    ):
        return "credits"
    if ("tests" in file.parts or "test" in file.parts or name.startswith("test_")
            or name == "tests.rs" or ".test." in name or name.endswith("Test.java")):
        return "tests"
    if path.removeprefix("client/").startswith((".github/workflows/", ".github/actions/", ".github/scripts/")):
        return "workflows"
    if path in ("rust/release/body.md", "rust/build.ps1"):
        return "delivery"
    if file.suffix.lower() in (".md", ".rst") or "ISSUE_TEMPLATE" in file.parts:
        return "docs"
    if (path.startswith(("rust/release/", "client/scripts/", "www/deploy/", "tools/release_", "tools/mirror"))
            or "packaging" in file.parts or "update" in path or "/releases/" in text or ".github.io/" in text):
        return "delivery"
    return "code"


def scan(root):
    """Use Git's tracked text file selection. Keep source lines out of both output formats."""
    result = subprocess.run(
        ["git", "--no-optional-locks", "grep", "--no-textconv", "--no-color", "--no-recurse-submodules",
         "--no-column", "--no-heading", "--no-break", "-z", "-n", "-IiF", "--full-name", "-e", "RamazanKara", "--"],
        cwd=root, capture_output=True,
    )
    if result.returncode not in (0, 1):
        raise RuntimeError(f"git grep failed (exit {result.returncode})")
    locations = []
    # Git separates both the path and the line number with NUL. Filenames can contain newlines.
    for path, number, text in re.findall(rb"([^\x00]+)\x00(\d+)\x00(.*)\n", result.stdout):
        path = path.decode("utf-8", "replace")
        text = text.decode("utf-8", "replace")
        if found := targets(path, text):
            locations.append(dict(path=path, line=int(number), targets=found, group=group(path, text)))
    return locations


def main(argv=None, root=ROOT):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--group", choices=GROUPS, help="list locations for one review group")
    parser.add_argument("--json", action="store_true", help="include all selected locations and targets")
    args = parser.parse_args(argv)
    try:
        locations = [row for row in scan(root) if not args.group or row["group"] == args.group]
    except (OSError, RuntimeError) as error:
        print(f"Inventory unavailable. {error}", file=sys.stderr)
        return 1
    counts = Counter(row["group"] for row in locations)
    if args.json:
        print(json.dumps(dict(counts=counts, locations=locations), indent=2))
    elif args.group:
        for row in locations:
            print(f"{row['path']}:{row['line']}  {', '.join(row['targets'])}")
    else:
        print(f"{len(locations)} matching lines across {len({r['path'] for r in locations})} tracked files")
        for key in GROUPS:
            print(f"{key:12} {counts[key]:5}")
        print("Use --group NAME for locations or --json for all groups. Preserve credits and history.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
