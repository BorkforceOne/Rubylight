"""Only Rubylight's installed systemd user unit, including home-folder installs."""

import os
import subprocess
from pathlib import Path

from . import Refused


def service(home: Path, action: str = "show") -> str:
    uid = os.geteuid()
    if not uid or action not in ("show", "start", "stop", "restart"):
        raise Refused("Use the Rubylight user service as the signed-in player.")
    runtime = f"/run/user/{uid}"
    env = {
        "HOME": str(home), "LC_ALL": "C", "XDG_RUNTIME_DIR": runtime,
        "DBUS_SESSION_BUS_ADDRESS": f"unix:path={runtime}/bus",
    }
    args = ["/usr/bin/systemctl", "--user", "--no-ask-password", action, "rubylight.service"]
    if action == "show":
        args.append("--property=LoadState,ActiveState")
    try:
        # The host allows up to 20 seconds to restore the desktop on stop.
        result = subprocess.run(args, env=env, stdin=subprocess.DEVNULL, capture_output=True,
                                text=True, timeout=3 if action == "show" else 30)
    except (OSError, subprocess.TimeoutExpired):
        raise Refused("Check the user service in Desktop Mode.") from None
    props = dict(line.split("=", 1) for line in result.stdout.splitlines() if "=" in line)
    if action == "show" and props.get("LoadState") == "not-found":
        return "missing"
    if result.returncode:
        raise Refused("Check journalctl --user -u rubylight.service -b in Desktop Mode.")
    if action != "show":
        return action
    if props.get("LoadState") != "loaded":
        raise Refused("Check that rubylight.service is installed and unmasked.")
    return props.get("ActiveState", "unknown")
