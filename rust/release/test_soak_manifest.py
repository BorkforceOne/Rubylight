"""Offline Windows soak ownership checks. No sockets, hosts or receivers are started."""
import hashlib
import json
from pathlib import Path
import socket
import subprocess
import tempfile
import unittest
from unittest.mock import Mock, patch

import soak_manifest as ownership
import mcp_e2e


class SoakOwnership(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.root = Path(work.name).resolve()
        self.release = self.root / 'butterpollo.exe'
        self.release.write_bytes(b'package')
        self.client = self.root / 'moonlight-client.exe'
        self.client.touch()
        self.digest = hashlib.sha256(self.release.read_bytes()).hexdigest()
        self.run = ownership.Run(self.root, self.root, self.client, self.digest)
        bindings = patch.object(ownership, 'owner_rows', side_effect=self.rows)
        bindings.start()
        self.addCleanup(bindings.stop)
        self.profile = self.root / 'config'
        self.profile.mkdir()
        (self.profile / 'sunshine.conf').write_text('port = 48723\n')

    def rows(self, udp):
        return [(port, socket.htonl(0x7f000001), self.run.host.pid)
                for port in ([48732, 48733, 48734, 48736] if udp else [48718, 48723, 48724, 48725, 48744])]

    def launch(self, exe, digest, pid):
        command = self.run.command(exe)
        host = Mock(pid=pid, args=command)
        host.poll.return_value = None
        with patch.object(ownership, 'started', return_value=pid * 10):
            self.run.bind(host, command, digest)
        return host

    def test_exact_native_policy_leaves_mcp_range_unchanged(self):
        data = self.run.plan.to_dict()
        self.assertEqual(ownership.validate(data), self.run.plan)
        self.assertTrue(mcp_e2e.validate_manifest(data))
        with self.assertRaises(ValueError):
            mcp_e2e.load_manifest(self.root / 'reservation.json')
        ports = data['ports']
        self.assertEqual(len(ports), 9)
        for invalid in [mcp_e2e.DEFAULT_ISOLATED_PORTS, mcp_e2e.derive_host_ports(48724), dict(ports, extra=48742),
                        dict(ports, rtsp=48010), dict(ports, http=48723.0),
                        *[{k: v for k, v in ports.items() if k != item} for item in ports]]:
            with self.subTest(ports=invalid), self.assertRaises(ownership.OwnershipError):
                ownership.validate(dict(data, ports=invalid))
        for change in (dict(isolated=False), dict(profile_dir='C:/ProgramData/Butterpollo/config'),
                       dict(host_pid=True), dict(host_pid=123), dict(schema_version=2),
                       dict(host_launch_args=data['host_launch_args'] + ['--port', '47989'])):
            with self.subTest(change=change), self.assertRaises(ownership.OwnershipError):
                ownership.validate(dict(data, **change))

    def test_only_a_fresh_matching_profile_and_unchanged_reservation_can_start(self):
        config = self.profile / 'sunshine.conf'
        for setting in ('', 'port=47989', 'port=48723\nPORT=48523'):
            config.write_text(setting)
            with self.assertRaisesRegex(ownership.OwnershipError, 'reserved HTTP port'):
                self.run.command(self.release)
        with self.assertRaisesRegex(ownership.OwnershipError, 'fresh'):
            ownership.Run(self.root, self.root, self.client, self.digest)
        config.write_text('port=48723')
        (self.root / 'reservation.json').write_text(json.dumps(dict(self.run.plan.to_dict(), run_id='other')))
        with self.assertRaisesRegex(ownership.OwnershipError, 'reservation changed'):
            self.run.command(self.release)
        (self.root / 'reservation.json').write_text('{"ports": {}, "ports": {}}')
        with self.assertRaisesRegex(ownership.OwnershipError, 'duplicate'):
            self.run.command(self.release)

    def test_debug_transition_needs_old_host_exit_and_preserves_both_builds(self):
        original = self.launch(self.release, self.digest, 41)
        release = self.run.live()
        debug = self.root / 'fault-host/butterpollo.exe'
        debug.parent.mkdir()
        debug.write_bytes(b'debug')
        with self.assertRaisesRegex(ownership.OwnershipError, 'still live'):
            self.run.command(debug)
        original.poll.return_value = original.wait.return_value = original.returncode = 1
        ownership.exited(self.root, release, original, 'host')
        digest = hashlib.sha256(debug.read_bytes()).hexdigest()
        replacement = self.launch(debug, digest, 42)
        fault = self.run.live()
        self.assertEqual(fault.run_id, release.run_id)
        self.assertEqual(fault.profile_dir, release.profile_dir)
        self.assertEqual((fault.host_exe, fault.build_sha, fault.host_pid, fault.host_started_unix_ms),
                         (str(debug), digest, 42, 420))
        self.assertEqual(ownership.load(self.root / ownership.NAME), release)
        self.assertEqual(ownership.load(debug.parent / ownership.NAME), fault)
        reservation = self.root / 'reservation.json'
        original_plan = reservation.read_bytes()
        reservation.unlink()
        with self.assertRaisesRegex(ownership.OwnershipError, 'cannot read reservation'):
            self.run.live()
        reservation.write_text(json.dumps(dict(self.run.plan.to_dict(), run_id='other')))
        with self.assertRaisesRegex(ownership.OwnershipError, 'reservation changed'):
            self.run.live()
        reservation.write_bytes(original_plan)
        replacement.poll.return_value = 1
        with self.assertRaisesRegex(ownership.OwnershipError, 'exited'):
            self.run.live()

    def test_only_missing_bindings_can_wait_at_startup(self):
        self.launch(self.release, self.digest, 41)
        for service, port in self.run.plan.ports.items():
            with self.subTest(service=service):
                def missing(udp):
                    return [row for row in self.rows(udp) if row[0] != port]
                with patch.object(ownership, 'owner_rows', side_effect=missing):
                    self.assertEqual(self.run.pending(), {service})
                    with self.assertRaisesRegex(ownership.OwnershipError, service):
                        self.run.live()
                for address, pid in [(0, 41), (socket.htonl(0x7f000001), 98)]:
                    # A second listener does not become safe because the expected one is present.
                    with (patch.object(ownership, 'owner_rows',
                                       side_effect=lambda udp: self.rows(udp) + [(port, address, pid)]),
                          self.assertRaisesRegex(ownership.OwnershipError, service)):
                        self.run.pending()
        with (patch.object(ownership, 'owner_rows', side_effect=PermissionError('denied')),
              self.assertRaisesRegex(ownership.OwnershipError, 'denied')):
            self.run.pending()

    def test_wrong_build_cannot_authorize_control(self):
        with self.assertRaisesRegex(ownership.OwnershipError, 'selected build'):
            self.launch(self.release, '0' * 64, 41)
        self.assertFalse((self.root / ownership.NAME).exists())

    def test_paired_child_needs_actual_receiver_exit_and_fresh_host(self):
        self.launch(self.release, self.digest, 41)
        pair = self.root / 'pair'
        pair.mkdir()
        env = dict(RUBYLIGHT_RUN_ID=self.run.plan.run_id, BUTTERPOLLO_TEST_HOST='127.0.0.1',
                   BUTTERPOLLO_TEST_PORT='48723', BUTTERPOLLO_TEST_CLIENT_EXE=str(self.client))
        with (patch.object(ownership, 'is_pid_alive', return_value=True),
              patch.object(ownership, 'probe_process_started_unix_ms', return_value=411) as stamp):
            with self.assertRaisesRegex(ownership.OwnershipError, 'stale'):
                ownership.pairing_host(pair, env)
            stamp.return_value = 410
            for key in ('RUBYLIGHT_RUN_ID', 'BUTTERPOLLO_TEST_HOST', 'BUTTERPOLLO_TEST_PORT', 'BUTTERPOLLO_TEST_CLIENT_HOST',
                        'BUTTERPOLLO_TEST_CLIENT_EXE', 'BUTTERPOLLO_TEST_RTSS_PROFILE'):
                with self.subTest(key=key), self.assertRaises(ownership.OwnershipError):
                    ownership.pairing_host(pair, {**env, key: 'other'})
            host = ownership.pairing_host(pair, env)
            with self.assertRaisesRegex(ownership.OwnershipError, 'pairing host changed'):
                ownership.pairing_host(pair, env, self.run.plan)
            with (patch.object(ownership, 'owner_rows', return_value=[]),
                  self.assertRaisesRegex(ownership.OwnershipError, 'missing listeners')):
                ownership.pairing_host(pair, env, host)
        command = [str(self.client), 'rtspenc://127.0.0.1:48744', 'hevc', '1920', '1080', '60', '8', '20000', '4']
        receiver = Mock(pid=99, args=command, returncode=0)
        with patch.object(ownership, 'started', return_value=411):
            child = ownership.bind_receiver(pair, host, receiver, command)
        with self.assertRaisesRegex(ownership.OwnershipError, 'cannot read receiver-exit'):
            self.run.paired(pair)
        receiver.poll.return_value = receiver.wait.return_value = 0
        ownership.finish_pairing(pair, child, receiver)
        self.run.paired(pair)
        (pair / 'receiver-exit.json').write_text('{"pid":99,"started_unix_ms":410,"exit_code":0}')
        with self.assertRaisesRegex(ownership.OwnershipError, 'unconfirmed'):
            self.run.paired(pair)
        (self.root / ownership.NAME).write_text(json.dumps(dict(host.to_dict(), host_pid=100)))
        with self.assertRaisesRegex(ownership.OwnershipError, 'manifest changed'):
            self.run.live()

    def test_pairing_failure_reaps_its_receiver_and_exit_three_wins_over_write_failure(self):
        receiver = Mock(returncode=None)
        receiver.poll.return_value = None
        receiver.wait.side_effect = subprocess.TimeoutExpired('receiver', 10)
        with self.assertRaises(subprocess.TimeoutExpired):
            ownership.finish_pairing(self.root, None, receiver)
        receiver.kill.assert_called_once_with()
        receiver.wait.assert_called_once_with(timeout=10)
        receiver.poll.return_value = receiver.returncode = 3
        with (patch.object(ownership, 'exited', side_effect=OSError('disk full')),
              patch('gpu_hang.exit_hang_process', side_effect=SystemExit(3)) as stop,
              self.assertRaises(SystemExit) as result):
            ownership.finish_pairing(self.root, Mock(), receiver)
        self.assertEqual(result.exception.code, 3)
        stop.assert_called_once_with(hard_exit=True)

    def test_windows_handle_identifies_the_actual_executable_pid_and_creation_time(self):
        kernel = Mock()
        kernel.GetProcessId.return_value = 120

        def times(handle, created, *_):
            created._obj.value = (11644473600000 + 12345) * 10000
            return 1

        def image(handle, flags, name, size):
            name.value = str(self.client)
            return 1

        kernel.GetProcessTimes.side_effect = times
        kernel.QueryFullProcessImageNameW.side_effect = image
        process = Mock(_handle=123, pid=120)
        with patch('ctypes.WinDLL', return_value=kernel, create=True):
            self.assertEqual(ownership.started(process, self.client), 12345)
            with self.assertRaises(ownership.OwnershipError):
                ownership.started(process, self.release)
            process.pid = 121
            with self.assertRaises(ownership.OwnershipError):
                ownership.started(process, self.client)

    def test_reject_foreign_or_unexpected_receiver_urls(self):
        for url in ('rtsp://127.0.0.1:48010', 'rtsp://localhost:48744', 'rtsp://127.0.0.1:48744/?x=1', None):
            with self.subTest(url=url), self.assertRaises(ownership.OwnershipError):
                ownership.check_url(url)


class SoakPorts(unittest.TestCase):
    def test_windows_ipv4_owner_tables_decode_listener_addresses_ports_and_pids(self):
        address = socket.htonl(0x7f000001)
        with patch('ctypes.windll', create=True) as dll:
            for udp, table, kind, row in (
                    (False, dll.iphlpapi.GetExtendedTcpTable, 3, [2, address, socket.htons(48725), 0, 0, 42]),
                    (True, dll.iphlpapi.GetExtendedUdpTable, 1, [address, socket.htons(48736), 42])):
                def query(data, size, ordered, family, table_class, reserved):
                    self.assertEqual((ordered, family, table_class, reserved), (False, socket.AF_INET, kind, 0))
                    if data is None or size._obj.value == 4:
                        size._obj.value = 4 if data is None else 4 * (1 + 2 * len(row))
                        return 122
                    data[:] = [2, *row, *row[:-1], 97]
                    return 0
                table.side_effect = query
                port = 48736 if udp else 48725
                self.assertEqual(list(ownership.owner_rows(udp)), [(port, address, 42), (port, address, 97)])
                self.assertEqual(table.call_count, 3)

    def test_windows_owner_table_errors_never_return_partial_evidence(self):
        with patch('ctypes.windll', create=True) as dll:
            for error in (0, 5, 122):
                def query(data, size, *_):
                    size._obj.value = 4
                    if data is None:
                        return 122
                    data[0] = 1
                    return error
                table = dll.iphlpapi.GetExtendedUdpTable
                table.reset_mock()
                table.side_effect = query
                with self.subTest(error=error), self.assertRaises(ownership.OwnershipError):
                    list(ownership.owner_rows(True))
                self.assertLessEqual(table.call_count, 4)

    def test_checks_every_tcp_and_udp_port_and_refuses_a_collision(self):
        try:
            import soak
        except ModuleNotFoundError as e:
            if e.name not in ('requests', 'urllib3'):
                raise
            self.skipTest(str(e))
        with patch('soak.socket.socket') as open_socket:
            check = open_socket.return_value.__enter__.return_value
            soak.check_ports()
            actual = {(s.args[1], b.args[0]) for s, b in zip(open_socket.call_args_list, check.bind.call_args_list)}
            expected = {(kind, ('127.0.0.1', port)) for kind, ports in (
                (socket.SOCK_STREAM, [48718, 48723, 48724, 48725, 48744]),
                (socket.SOCK_DGRAM, [48732, 48733, 48734, 48736])) for port in ports}
            self.assertEqual(actual, expected)
            check.bind.side_effect = OSError('busy')
            with self.assertRaisesRegex(OSError, 'busy'):
                soak.check_ports()


if __name__ == '__main__':
    unittest.main()
