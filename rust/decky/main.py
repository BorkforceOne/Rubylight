"""Decky RPCs for the local Rubylight user service and signed-in console."""

from __future__ import annotations

import asyncio
import http.client
import os
import ssl
import sys
import threading
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent / "py_modules"))
from rubylight_decky import Refused
from rubylight_decky.console import Console, console_port
from rubylight_decky.service import service


class Plugin:
    def __init__(self):
        try:
            import decky
            self.home = Path(decky.DECKY_USER_HOME)
        except ImportError:
            self.home = Path.home()
        # Decky's service can pass on its own home and runtime directories.
        config = Path(os.environ.get("XDG_CONFIG_HOME") or self.home / ".config")
        if not config.is_absolute() or config.is_relative_to("/root"):
            config = self.home / ".config"
        self.profile = config / "rubylight"
        self._console = None
        self._lock = threading.Lock()

    def _run(self, action):
        with self._lock:
            try:
                if not os.geteuid():
                    raise Refused("Load Rubylight as your normal user.")
                return {"ok": True, **(action() or {})}
            except Refused as e:
                message = str(e)
            except ssl.SSLError:
                message = "Could not verify the local console certificate."
            except (OSError, http.client.HTTPException):
                message = "Console unreachable. Check the user service and loopback address."
            except (KeyError, ValueError, TypeError, AttributeError):
                message = "Unexpected console reply. Check your Rubylight version."
            return {"ok": False, "error": message}

    def _local(self):
        if self._console is None:
            self._console = Console(self.profile)
        else:
            self._console.port = console_port(self.profile)
        return self._console

    def _state(self):
        try:
            unit = service(self.home)
        except Refused:
            unit = "unknown"
        try:
            console = self._local()
        except Refused as e:
            # Keep systemd recovery and local sign-out usable with a damaged live port file.
            return {"unit": unit, "auth": "offline", "notice": str(e),
                    "canLogout": bool(self._console and self._console.access)}
        state = {"unit": unit, "port": console.port, "auth": "offline"}
        try:
            state.update(console.snapshot())
        except (FileNotFoundError, ConnectionRefusedError):
            pass
        except Refused as e:
            state.update(auth="error" if console.access else "login", notice=str(e))
        except ssl.SSLError:
            state["notice"] = "Could not verify the local console certificate."
        except (OSError, http.client.HTTPException):
            state["notice"] = "Local console unavailable."
        # A restart can briefly interrupt polling. Only the host knows if the session expired.
        if state["auth"] == "offline" and console.access:
            state["canLogout"] = True
        return state

    async def get_state(self):
        return await asyncio.to_thread(self._run, self._state)

    async def control(self, action):
        def change():
            if action not in ("start", "stop", "restart"):
                raise Refused("Unknown service action.")
            service(self.home, action)
        return await asyncio.to_thread(self._run, change)

    async def login(self, username, password):
        return await asyncio.to_thread(self._run, lambda: self._local().login(username, password))

    async def logout(self):
        return await asyncio.to_thread(self._run, lambda: self._console and self._console.logout())

    async def disconnect(self, uuid):
        return await asyncio.to_thread(self._run, lambda: self._local().disconnect(uuid))

    async def approve(self, device, request, pin):
        return await asyncio.to_thread(self._run, lambda: self._local().approve(device, request, pin))

    async def pairing_qr(self):
        return await asyncio.to_thread(self._run, lambda: self._local().qr())

    async def _unload(self):
        if self._console:
            await self.logout()
