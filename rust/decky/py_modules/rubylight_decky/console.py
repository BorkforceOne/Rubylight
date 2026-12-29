"""A short-lived console login, trusted only on this user's HTTPS loopback listener."""

from __future__ import annotations

import http.client
import json
import re
import ssl
import time
from contextlib import closing
from pathlib import Path

from . import Refused


def console_port(profile: Path) -> int:
    # Match the launcher: port.conf records the running host, while edited settings
    # may still be waiting for a restart. Never guess when the live file is damaged.
    for name in ("port.conf", "sunshine.conf"):
        try:
            with (profile / name).open(encoding="utf-8") as config:
                port = None
                for line in config:
                    match = re.fullmatch(r"""port\s*=\s*(["']?)([0-9]{1,5})\1\s*(?:#.*)?""", line.strip())
                    if match:
                        port = int(match[2])
        except FileNotFoundError:
            continue
        if port is not None and 1029 <= port <= 65514:
            return port + 1
        if name == "port.conf":
            raise Refused("Invalid port.conf. Restart Rubylight in Desktop Mode.")
    return 47990


class Console:
    def __init__(self, profile: Path):
        self.profile = profile
        self.port = console_port(profile)
        self.clear()

    def clear(self):
        self.access = self.csrf = ""
        self.meta = {}
        self.next_meta = 0

    def _request(self, path: str, data=None, anonymous="") -> dict:
        headers = {"User-Agent": "Rubylight-Decky", "Content-Type": "application/json"}
        if anonymous:
            headers.update({"Cookie": f"__Host-apollo_anon_csrf={anonymous}", "X-CSRF-Token": anonymous})
        elif self.access:
            headers.update({"Cookie": f"__Host-apollo_session={self.access}", "X-CSRF-Token": self.csrf})
        elif path not in ("auth/status", "csrf-token"):
            raise Refused("Sign in to the local console first.")
        if data is None:
            headers["X-Rubylight-Poll"] = "1"

        # No proxy, redirects, ambient CA bundle or SSLKEYLOGFILE. The console CA
        # is separate from the host's pairing identity and covers 127.0.0.1.
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
        context.load_verify_locations(cafile=str(self.profile / "credentials/console-root.pem"))
        with closing(http.client.HTTPSConnection("127.0.0.1", self.port, context=context, timeout=5)) as conn:
            body = None if data is None else json.dumps(data).encode()
            conn.request("GET" if body is None else "POST", "/api/" + path, body, headers)
            reply = conn.getresponse()
            if reply.status == 401:
                self.clear()
                raise Refused("Check your console username and password." if anonymous else
                              "Your console session ended. Sign in again.")
            if reply.status == 429:
                raise Refused("Too many attempts. Wait a minute before signing in again.")
            if reply.status != 200:
                raise Refused("The console declined the request. Refresh and check the console.")
            raw = reply.read(4 * 1024 * 1024 + 1)
            if len(raw) > 4 * 1024 * 1024:
                raise Refused("The console response was too large.")
            result = json.loads(raw)
            if result.get("status") is not True:
                raise Refused("The console declined the request. Refresh and try again.")
            if path == "csrf-token":
                token = result["csrf_token"]
                cookie = reply.getheader("Set-Cookie", "").split(";", 1)[0]
                if not token or cookie != f"__Host-apollo_anon_csrf={token}":
                    raise Refused("The console did not issue a sign-in cookie.")
            return result

    def login(self, username: str, password: str):
        if self.access:
            raise Refused("Sign out before signing in again.")
        anonymous = self._request("csrf-token")["csrf_token"]
        reply = self._request("auth/login", {"username": username, "password": password,
                                              "remember_me": False}, anonymous)
        self.access, self.csrf = reply["access_token"], reply["csrf_token"]

    def logout(self):
        try:
            if self.access:
                self._request("auth/logout", {})
        finally:
            self.clear()

    def streams(self) -> list:
        sessions = self._request("rtsp/sessions")["sessions"]
        return [s for s in sessions if s["state"] == "RUNNING" and s["role"] != "input_only"]

    def disconnect(self, uuid: str):
        if not uuid or not any(s["uuid"] == uuid for s in self.streams()):
            raise Refused("That viewer has already disconnected.")
        self._request("clients/disconnect", {"uuid": uuid})

    def pending(self) -> list:
        return [{k: p[k] for k in ("uniqueid", "request_id", "name", "address", "internet", "webrtc")}
                for p in self._request("clients/pending")["requests"]]

    def approve(self, device: str, request: str, pin: str):
        if not all(isinstance(s, str) and s for s in (device, request, pin)) or not re.fullmatch("[0-9]{4}", pin):
            raise Refused("Select a request and enter its four-digit PIN.")
        # Both IDs are mandatory. Never use the console's legacy sole-request fallback.
        self._request("pin", {"uniqueid": device, "request_id": request, "pin": pin})

    def qr(self) -> dict:
        reply = self._request("pairing/qr", {})
        codes = []
        for code in reply["codes"]:
            # Render only the host's QR modules. Never forward the invitation URI or raw markup.
            size = re.search(r'viewBox="0 0 (\d+) \1"', code["svg"])
            path = re.search(r'<path d="((?:M\d+,\d+h1v1h-1z)+)"', code["svg"])
            if size and path:
                codes.append({"address": code["address"], "size": int(size[1]), "path": path[1]})
        if not codes:
            raise Refused("No code available. Check the network and console.")
        return {"codes": codes, "seconds": reply["expires_in_seconds"]}

    def snapshot(self) -> dict:
        if not self.access:
            configured = self._request("auth/status")["credentials_configured"]
            return {"auth": "login" if configured else "setup"}
        status = self._request("session/status")
        streams = self.streams()
        clients = self._request("clients/list?compact=1")["clients"]
        if time.monotonic() >= self.next_meta:
            # Metadata also inventories hardware. Keep it out of the fast poll.
            meta = self._request("meta")
            self.meta = {"addresses": meta["pc_addresses"], "version": meta["version"],
                         "host": meta["host_name"]}
            self.next_meta = time.monotonic() + 60
        return {
            **self.meta, "auth": "signed", "app": status["appName"], "paused": status["paused"],
            "encoderFailed": status["lastEncoderProbeFailed"], "pending": self.pending(),
            "devices": [{key: c[key] for key in ("name", "uuid", "connected", "enabled")} for c in clients],
            "streams": [{key: s[key] for key in ("uuid", "device_name", "width", "height", "fps",
                         "video_format", "encoder_bitrate_kbps", "hdr", "encoder")} for s in streams],
        }
