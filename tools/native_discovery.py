"""Explore native API v1 discovery offline using examples or saved response bodies."""

import argparse
import json
import xml.etree.ElementTree as ET
from pathlib import Path

# These two reads each need one grant. Other endpoints have their own rules.
PERMISSION = {"files.download": "file_download", "library": "list"}


def discover(serverinfo, read_capabilities=None, feature="files.download"):
    """Only read the second reply when a paired host advertises v1 or newer."""
    root = ET.fromstring(serverinfo)
    if root.tag != "root" or root.get("status_code") != "200":
        raise ValueError("expected a successful /serverinfo reply")
    version = root.findtext("NativeApiVersion")
    if version is None:
        return "No native API advertised. Use the classic app list."
    version = version.strip()
    if not version.isascii() or not version.isdecimal() or int(version) > 65535:
        raise ValueError("invalid NativeApiVersion")
    if int(version) == 0 or root.findtext("PairStatus", "").strip() != "1":
        return "Paired HTTPS required. Skip native discovery."
    if read_capabilities is None:
        return "Native API v1 advertised. Supply the /api/native/v1/capabilities reply."

    features, permissions = parse_capabilities(read_capabilities())
    if feature not in features:
        return f"Host does not offer {feature}."
    grant = PERMISSION[feature]
    if not permissions.get(grant, False):
        return f"Host offers {feature}. This device lacks {grant} permission."
    return f"{feature} is available to this device."


def parse_capabilities(body):
    """Check the v1 fields while ignoring additions from newer hosts."""
    caps = json.loads(body)
    version = caps.get("api_version") if isinstance(caps, dict) else None
    if type(version) is not int or version != 1:
        raise ValueError("expected api_version 1 from /api/native/v1/capabilities")
    host = caps.get("host")
    if not isinstance(host, dict) or not all(
        isinstance(host.get(key), str) for key in ("name", "version", "unique_id")
    ):
        raise ValueError("invalid host information")
    features = caps.get("features")
    if not isinstance(features, list) or not all(isinstance(item, str) for item in features):
        raise ValueError("expected a list of feature names")
    permissions = caps.get("permissions")
    if not isinstance(permissions, dict) or not all(
        isinstance(permissions.get(key), bool) for key in ("list", "view", "launch", "host_control")
    ):
        raise ValueError("missing or invalid device permissions")
    # Older hosts omit these grants, which means false.
    for key in ("file_download", "file_upload"):
        if not isinstance(permissions.get(key, False), bool):
            raise ValueError(f"expected a boolean for {key}")
    return features, permissions


def examples(feature):
    paired = """<root status_code="200">
        <PairStatus>1</PairStatus><NativeApiVersion>1</NativeApiVersion>
    </root>"""
    grants = {
        "list": True, "view": True, "launch": False, "host_control": False,
        "file_download": True,
    }
    caps = {
        "api_version": 1,
        "host": {"name": "Example", "version": "3.1.0", "unique_id": "example"},
        "features": ["library", "files.download"],
        "permissions": grants,
    }

    def show(label, **changes):
        body = json.dumps({**caps, **changes})
        print(f"{label:<15}", discover(paired, lambda: body, feature))

    show("Paired device")
    show("No grant", permissions={**grants, PERMISSION[feature]: False})
    show("Library only", features=["library"])
    print("Classic host   ", discover('<root status_code="200"><PairStatus>1</PairStatus></root>'))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--feature", choices=PERMISSION, default="files.download",
        help="feature to check (defaults to %(default)s)",
    )
    parser.add_argument("serverinfo", type=Path, nargs="?", help="saved /serverinfo XML")
    parser.add_argument("capabilities", type=Path, nargs="?", help="saved v1 capabilities JSON")
    args = parser.parse_args()
    if args.serverinfo is None:
        examples(args.feature)
        return
    try:
        read_caps = args.capabilities.read_bytes if args.capabilities else None
        print(discover(args.serverinfo.read_text(encoding="utf-8-sig"), read_caps, args.feature))
    except (OSError, ValueError, ET.ParseError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
