"""Exercise Decky RPCs against an isolated, authenticated HTTPS console and a fake user unit."""

import json
import ssl
import subprocess
import sys
import tempfile
import threading
import unittest
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
import main
from rubylight_decky.console import console_port


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def reply(self, status=200, **values):
        self.send_response(status)
        if self.path == "/api/csrf-token" and self.server.issue_cookie:
            self.send_header("Set-Cookie", "__Host-apollo_anon_csrf=anon; Secure; HttpOnly; Path=/")
        self.end_headers()
        self.wfile.write(json.dumps({"status": status == 200, **values}).encode())

    def do_GET(self):
        host = self.server
        host.calls.append(self.path)
        if self.headers.get("X-Rubylight-Poll") != "1":
            return self.reply(403)
        if self.path == "/api/auth/status":
            return self.reply(credentials_configured=host.configured)
        if self.path == "/api/csrf-token":
            return self.reply(csrf_token="anon")
        if host.expired or self.headers.get("Cookie") != "__Host-apollo_session=session-private":
            return self.reply(401)
        if self.path == "/api/meta":
            return self.reply(pc_addresses=["192.0.2.1", "2001:db8::1"], version="test", host_name="Home")
        if self.path == "/api/session/status":
            return self.reply(appName="Desktop", paused=False, lastEncoderProbeFailed=True)
        if self.path == "/api/rtsp/sessions":
            viewer = dict(uuid="a#screen2", device_name="Desk", role="stream", state="RUNNING",
                          width=1920, height=1080, fps=60, video_format=2, encoder_bitrate_kbps=32000,
                          hdr=True, encoder="VA-API", extra="stats-private")
            return self.reply(sessions=[viewer, dict(viewer, uuid="b", state="STOPPING"),
                                        dict(viewer, uuid="c", role="input_only")])
        if self.path == "/api/clients/list?compact=1":
            return self.reply(clients=[dict(name="Desk", uuid="a", connected=True,
                                            enabled=True, extra="client-private")])
        if self.path == "/api/clients/pending":
            return self.reply(requests=[dict(name="Sofa", uniqueid="d", request_id="17", internet=True,
                                             address="192.0.2.2", webrtc=False)])
        self.reply(404)

    def do_POST(self):
        host = self.server
        host.calls.append(self.path)
        data = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        cookie = self.headers.get("Cookie")
        csrf = self.headers.get("X-CSRF-Token")
        if self.path == "/api/auth/login":
            if cookie != "__Host-apollo_anon_csrf=anon" or csrf != "anon":
                return self.reply(403)
            if data != dict(username="user", password="password-private", remember_me=False):
                return self.reply(401, error="error-private")
            return self.reply(access_token="session-private", csrf_token="csrf-private",
                              refresh_token="refresh-private")
        if cookie != "__Host-apollo_session=session-private" or csrf != "csrf-private" or host.expired:
            return self.reply(401)
        if self.path == "/api/pin":
            if data != dict(uniqueid="d", request_id="17", pin="0012"):
                return self.reply(400, error="pin-private")
        elif self.path == "/api/clients/disconnect":
            if data != {"uuid": "a#screen2"}:
                return self.reply(400)
        elif self.path == "/api/pairing/qr":
            return self.reply(codes=[dict(address="192.0.2.1", uri="uri-private",
                                          svg='<svg viewBox="0 0 57 57"><path d="M4,4h1v1h-1z"/></svg>')],
                              expires_in_seconds=172)
        elif self.path != "/api/auth/logout":
            return self.reply(404)
        self.reply()


def certificate(directory):
    """Ephemeral CA and server, with the same loopback IP SAN as the host."""
    def openssl(*args):
        subprocess.run(["openssl", *args], cwd=directory, check=True, capture_output=True, timeout=15)

    opts = ["-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1", "-nodes", "-days", "1"]
    openssl("req", "-x509", *opts, "-subj", "/CN=Console test root", "-addext", "basicConstraints=critical,CA:TRUE",
            "-keyout", "root.key", "-out", "console-root.pem")
    openssl("req", "-new", *opts, "-subj", "/CN=localhost", "-keyout", "leaf.key", "-out", "request")
    (directory / "extensions").write_text("basicConstraints=critical,CA:FALSE\nsubjectAltName=IP:127.0.0.1\n")
    openssl("x509", "-req", "-in", "request", "-CA", "console-root.pem", "-CAkey", "root.key",
            "-CAcreateserial", "-extfile", "extensions", "-out", "leaf.pem")


class PluginTests(unittest.IsolatedAsyncioTestCase):
    @classmethod
    def setUpClass(cls):
        temp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(temp.cleanup)
        cls.profile = Path(temp.name)
        certs = cls.profile / "credentials"
        certs.mkdir()
        certificate(certs)
        cls.host = HTTPServer(("127.0.0.1", 0), Handler)
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(certs / "leaf.pem", certs / "leaf.key")
        cls.host.socket = context.wrap_socket(cls.host.socket, server_side=True)
        (cls.profile / "sunshine.conf").write_text(f"port = {cls.host.server_port - 1} # custom\n")
        thread = threading.Thread(target=cls.host.serve_forever, daemon=True)
        thread.start()
        cls.addClassCleanup(cls.host.server_close)
        cls.addClassCleanup(cls.host.shutdown)

    def setUp(self):
        self.host.expired = False
        self.host.issue_cookie = True
        self.host.configured = True
        self.host.calls = []
        self.plugin = main.Plugin()
        self.plugin.profile = self.profile
        self.system = self.enterContext(patch("subprocess.run"))
        self.system.return_value = subprocess.CompletedProcess([], 0, "LoadState=loaded\nActiveState=active\n")
        self.enterContext(patch("os.geteuid", return_value=1001, create=True))

    async def signed(self):
        self.assertEqual(await self.plugin.login("user", "password-private"), {"ok": True})

    async def test_setup_and_unauthenticated_checks_only_read_auth_status(self):
        self.host.configured = False
        self.assertEqual((await self.plugin.get_state())["auth"], "setup")
        self.host.configured = True
        self.assertEqual((await self.plugin.get_state())["auth"], "login")
        self.assertEqual(self.host.calls, ["/api/auth/status"] * 2)

    async def test_no_mutations_without_login(self):
        for result in (await self.plugin.approve("d", "17", "0012"), await self.plugin.pairing_qr(),
                       await self.plugin.disconnect("a")):
            self.assertFalse(result["ok"])
        self.assertEqual(self.host.calls, [])

    async def test_failed_login_does_not_echo_errors_or_password(self):
        result = await self.plugin.login("user", "wrong-private")
        self.assertFalse(result["ok"])
        self.assertNotIn("private", str(result))
        self.assertEqual(self.host.calls, ["/api/csrf-token", "/api/auth/login"])

    async def test_missing_csrf_cookie_stops_before_password_submission(self):
        self.host.issue_cookie = False
        self.assertFalse((await self.plugin.login("user", "password-private"))["ok"])
        self.assertEqual(self.host.calls, ["/api/csrf-token"])

    async def test_restart_and_timeout_preserve_the_session_without_replaying_credentials(self):
        await self.signed()
        for error in (ConnectionRefusedError, TimeoutError):
            with patch("http.client.HTTPSConnection.connect", side_effect=error):
                offline = await self.plugin.get_state()
                self.assertEqual(offline["auth"], "offline")
                self.assertTrue(offline["canLogout"])
                self.assertNotIn("private", str(offline))
            self.assertEqual((await self.plugin.get_state())["auth"], "signed")
        self.assertEqual(self.host.calls.count("/api/auth/login"), 1)

    async def test_offline_logout_still_forgets_the_session(self):
        await self.signed()
        with patch("http.client.HTTPSConnection.connect", side_effect=ConnectionRefusedError):
            self.assertFalse((await self.plugin.logout())["ok"])
        self.assertEqual((await self.plugin.get_state())["auth"], "login")

    async def test_bad_live_port_keeps_service_recovery_available_without_connecting(self):
        with tempfile.TemporaryDirectory() as temp:
            self.plugin.profile = Path(temp)
            (self.plugin.profile / "port.conf").write_text("port = bad")
            state = await self.plugin.get_state()
            self.assertEqual(state["unit"], "active")
            self.assertIn("port.conf", state["notice"])
            self.assertNotIn("port", state)
            self.assertEqual(self.host.calls, [])

    async def test_only_selected_fields_reach_the_panel(self):
        await self.signed()
        state = await self.plugin.get_state()
        self.assertEqual(state["auth"], "signed")
        self.assertEqual(state["app"], "Desktop")
        self.assertTrue(state["encoderFailed"])
        self.assertEqual(state["addresses"], ["192.0.2.1", "2001:db8::1"])
        self.assertEqual([s["uuid"] for s in state["streams"]], ["a#screen2"])
        self.assertEqual(state["streams"][0]["encoder_bitrate_kbps"], 32000)
        self.assertTrue(state["devices"][0]["connected"])
        self.assertTrue(state["pending"][0]["internet"])
        self.assertNotIn("private", str(state))
        await self.plugin.get_state()
        self.assertEqual(self.host.calls.count("/api/meta"), 1)
        self.assertNotIn("/api/pairing/qr", self.host.calls)

    async def test_pin_keeps_leading_zeroes_and_both_ids(self):
        await self.signed()
        for pin in ("123", "00001", "０１２３", "00ab", 1234):
            self.assertFalse((await self.plugin.approve("d", "17", pin))["ok"])
        self.assertFalse((await self.plugin.approve("d", "", "0012"))["ok"])
        self.assertNotIn("/api/pin", self.host.calls)
        stale = await self.plugin.approve("d", "16", "0012")
        self.assertFalse(stale["ok"])
        self.assertNotIn("private", str(stale))
        self.assertTrue((await self.plugin.approve("d", "17", "0012"))["ok"])

    async def test_qr_only_returns_drawing_and_lifetime(self):
        await self.signed()
        self.assertEqual(await self.plugin.pairing_qr(), dict(ok=True, seconds=172, codes=[
            dict(address="192.0.2.1", size=57, path="M4,4h1v1h-1z")]))

    async def test_disconnect_targets_only_a_current_viewer(self):
        await self.signed()
        for uuid in ("", "b", "c", "stale"):
            self.assertFalse((await self.plugin.disconnect(uuid))["ok"])
        self.assertTrue((await self.plugin.disconnect("a#screen2"))["ok"])
        self.assertEqual(self.host.calls.count("/api/clients/disconnect"), 1)

    async def test_expiry_clears_session_and_never_replays_password(self):
        await self.signed()
        self.host.expired = True
        self.assertEqual((await self.plugin.get_state())["auth"], "login")
        self.assertFalse((await self.plugin.pairing_qr())["ok"])
        self.assertEqual(self.host.calls.count("/api/auth/login"), 1)

    async def test_unload_logs_out(self):
        await self.signed()
        await self.plugin._unload()
        self.assertEqual(self.host.calls[-1], "/api/auth/logout")
        self.assertEqual((await self.plugin.get_state())["auth"], "login")

    async def test_wrong_root_stops_before_login(self):
        with tempfile.TemporaryDirectory() as temp:
            profile = Path(temp)
            (profile / "credentials").mkdir()
            (profile / "sunshine.conf").write_bytes((self.profile / "sunshine.conf").read_bytes())
            (profile / "credentials/console-root.pem").write_bytes((self.profile / "credentials/leaf.pem").read_bytes())
            self.plugin.profile = profile
            result = await self.plugin.login("user", "password-private")
            self.assertFalse(result["ok"])
            self.assertIn("certificate", result["error"])
            self.assertEqual(self.host.calls, [])

    async def test_service_actions_have_fixed_arguments_and_player_bus(self):
        for action in ("start", "stop", "restart"):
            self.assertTrue((await self.plugin.control(action))["ok"])
            args, kwargs = self.system.call_args
            self.assertEqual(args[0], ["/usr/bin/systemctl", "--user", "--no-ask-password", action, "rubylight.service"])
            self.assertEqual(kwargs["env"]["DBUS_SESSION_BUS_ADDRESS"], "unix:path=/run/user/1001/bus")
            self.assertFalse(kwargs.get("shell"))
        self.assertFalse((await self.plugin.control("restart other"))["ok"])
        self.assertEqual(self.system.call_count, 3)

    async def test_root_is_refused(self):
        with patch("os.geteuid", return_value=0):
            self.assertFalse((await self.plugin.control("start"))["ok"])
            self.assertFalse((await self.plugin.get_state())["ok"])
        self.system.assert_not_called()
        self.assertEqual(self.host.calls, [])

    async def test_missing_stopped_and_failed_units_without_a_console(self):
        with tempfile.TemporaryDirectory() as temp:
            self.plugin.profile = Path(temp)
            for load, active, expected in (("not-found", "inactive", "missing"),
                                           ("loaded", "inactive", "inactive"), ("loaded", "failed", "failed")):
                self.system.return_value.stdout = f"LoadState={load}\nActiveState={active}\n"
                self.assertEqual(await self.plugin.get_state(), dict(ok=True, auth="offline", unit=expected, port=47990))

    async def test_service_failure_never_relays_process_output(self):
        self.system.return_value = subprocess.CompletedProcess([], 1, "private", "private")
        result = await self.plugin.control("start")
        self.assertFalse(result["ok"])
        self.assertNotIn("private", str(result))
        self.assertEqual((await self.plugin.get_state())["unit"], "unknown")

    def test_live_port_wins_over_pending_settings_and_allows_quoted_values(self):
        with tempfile.TemporaryDirectory() as temp:
            profile = Path(temp)
            (profile / "sunshine.conf").write_text('port = "48000" # saved\n')
            self.assertEqual(console_port(profile), 48001)
            live = profile / "port.conf"
            for value in ("48100", "'48100'", '"48100"'):
                live.write_text(f"port = {value}\n")
                self.assertEqual(console_port(profile), 48101)
            for value in ("0", "65515", '"48100', "oops"):
                live.write_text(f"port = {value}\n")
                with self.assertRaises(main.Refused):
                    console_port(profile)

    def test_port_bounds(self):
        with tempfile.TemporaryDirectory() as temp:
            profile = Path(temp)
            for value in ("0", "1028", "65515", "9999999", "example.org"):
                (profile / "sunshine.conf").write_text("port=" + value)
                self.assertEqual(console_port(profile), 47990)
