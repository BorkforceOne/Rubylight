"""Ownership evidence for the native Windows soak, including interop's Moonlight child."""
import ctypes
from dataclasses import fields, replace
import hashlib
import json
from pathlib import Path
import socket
import sys
import uuid

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'tools'))
from mcp_e2e import (MANIFEST_SCHEMA_VERSION, RunManifest, derive_host_ports, is_installed_profile_dir,
                     is_pid_alive, probe_process_started_unix_ms, utc_now_iso, validate_manifest_fields)

PORT = 48723
NAME = 'run-manifest.json'
UDP_SERVICES = {'video', 'audio', 'control', 'mic'}


class OwnershipError(ValueError):
    """Unverified ownership stops the entire soak, including later cases."""


def require(condition, reason):
    if not condition:
        raise OwnershipError(f'soak ownership: {reason}')


def sha256(path):
    digest = hashlib.sha256()
    with path.open('rb') as binary:
        for block in iter(lambda: binary.read(1024 * 1024), b''):
            digest.update(block)
    return digest.hexdigest()


def host_args(profile, assets):
    return ['--config-dir', str(profile), '--assets', str(assets),
            '--port', str(PORT), '--bind', '127.0.0.1', '--no-tray']


def validate(data):
    # This native runner has exactly one port map. MCP and its doctor keep
    # their own 48518..48599 policy, even for an otherwise valid soak file.
    errors = validate_manifest_fields(data)
    require(not errors, '; '.join(errors))
    require(data.keys() == {field.name for field in fields(RunManifest)}
            and type(data['schema_version']) is int and data['schema_version'] == MANIFEST_SCHEMA_VERSION,
            'wrong or incomplete manifest schema')
    require(data['ports'] == derive_host_ports(PORT) and all(type(p) is int for p in data['ports'].values()),
            'incomplete or mismatched 48723 port map')
    for role in ('host', 'client'):
        require(data[role + '_exe'] and Path(data[role + '_exe']).is_absolute() and data[role + '_pipe'] is None
                and bool(data[role + '_pid']) == bool(data[role + '_started_unix_ms']), f'invalid {role} identity')
    m = RunManifest(**data)
    args = m.host_launch_args
    require(Path(m.profile_dir).is_absolute() and len(args) > 3 and Path(args[3]).is_absolute()
            and args == host_args(m.profile_dir, args[3]), 'wrong host profile, bind or port')
    if m.client_pid:
        require(m.host_pid and m.client_pid != m.host_pid and m.client_started_unix_ms >= m.host_started_unix_ms
                and len(m.client_launch_args) == 8, 'invalid receiver identity')
        check_url(m.client_launch_args[0])
    else:
        require(not m.client_launch_args, 'unexpected receiver arguments')
    return m


def read(path):
    def unique(items):
        obj = dict(items)
        require(len(items) == len(obj), 'duplicate JSON key')
        return obj

    try:
        require(path.resolve(strict=True) == path, 'redirected ownership record')
        return json.loads(path.read_text(encoding='utf-8'), object_pairs_hook=unique)
    except (OSError, UnicodeError, json.JSONDecodeError) as error:
        raise OwnershipError(f'cannot read {path.name}: {error}') from error


def load(path):
    return validate(read(path))


def save(path, manifest):
    data = manifest.to_dict()
    validate(data)
    require(path.resolve() == path, 'redirected manifest')
    with path.open('x', encoding='utf-8') as output:
        json.dump(data, output, indent=2)
    require(load(path) == manifest, 'manifest readback failed')


def started(process, executable):
    """Use the original Popen handle, including for a short-lived receiver."""
    kernel = ctypes.WinDLL('kernel32', use_last_error=True)
    handle = ctypes.c_void_p(int(process._handle))
    times = [ctypes.c_ulonglong() for _ in range(4)]
    size = ctypes.c_ulong(32768)
    name = ctypes.create_unicode_buffer(size.value)
    require(kernel.GetProcessId(handle) == process.pid and
            kernel.GetProcessTimes(handle, *(ctypes.byref(t) for t in times)) and
            kernel.QueryFullProcessImageNameW(handle, 0, name, ctypes.byref(size)) and
            Path(name.value).resolve(strict=True) == Path(executable), 'unverified child executable or PID')
    stamp = times[0].value // 10000 - 11644473600000
    require(stamp > 0, 'missing process creation time')
    return stamp


def owner_rows(udp):
    """Windows IP Helper IPv4 listener/endpoint rows, as in windows/io/src/workstation/rdp.rs."""
    api = ctypes.windll.iphlpapi
    # MIB_UDPROW_OWNER_PID and MIB_TCPROW_OWNER_PID consist of DWORDs.
    # TCP_TABLE_OWNER_PID_LISTENER excludes accepted connections and TIME_WAIT.
    if udp:
        query, kind, width, addr = api.GetExtendedUdpTable, 1, 3, 0
    else:
        query, kind, width, addr = api.GetExtendedTcpTable, 3, 6, 1
    size = ctypes.c_uint32()
    data = None
    for _ in range(4):
        error = query(data, ctypes.byref(size), False, socket.AF_INET, kind, 0)
        if error == 122:  # ERROR_INSUFFICIENT_BUFFER, including the initial size query.
            require(4 <= size.value <= 64 << 20, 'invalid Windows IP table size')
            data = (ctypes.c_uint32 * ((size.value + 3) // 4))()
            continue
        require(not error and data is not None and 4 <= size.value <= ctypes.sizeof(data),
                f'cannot read Windows port owners (error {error})')
        require(data[0] <= (size.value - 4) // (width * 4), 'truncated Windows IP table')
        for i in range(1, 1 + width * data[0], width):
            yield (socket.ntohs(data[i + addr + 1] & 0xffff), data[i + addr], data[i + width - 1])
        return
    raise OwnershipError('Windows IP table changed during the ownership check')


def missing_bindings(host):
    """Only absence during startup can be transient. A conflicting row always stops the run."""
    missing = set(host.ports)
    for udp in (False, True):
        names = {port: name for name, port in host.ports.items() if (name in UDP_SERVICES) == udp}
        try:
            for port, address, pid in owner_rows(udp):
                if port in names:
                    require(pid == host.host_pid and address == socket.htonl(0x7f000001),
                            f'{names[port]} port {port} is not exclusively bound by the loopback host')
                    missing.discard(names[port])
        except (OSError, AttributeError, ctypes.ArgumentError) as error:
            raise OwnershipError(f'cannot inspect Windows port owners: {error}') from error
    return missing


class Run:
    """Keep immutable release and debug snapshots under one run ID and profile."""

    def __init__(self, run, package, client, host_sha256):
        profile = run / 'config'
        require(not profile.exists() and profile.resolve() == profile, 'profile must be fresh')
        self.root = run
        self.host = None
        self.plan = RunManifest(
            run_id='soak-' + uuid.uuid4().hex, build_sha=host_sha256, created_utc=utc_now_iso(),
            profile_dir=str(profile), ports=derive_host_ports(PORT), host_pipe=None, client_pipe=None,
            host_pid=None, host_exe=str(package / 'butterpollo.exe'), client_pid=None, client_exe=str(client),
            host_launch_args=host_args(profile, package / 'assets/web'))
        save(run / 'reservation.json', self.plan)

    def reserved(self):
        require(load(self.root / 'reservation.json') == self.plan, 'reservation changed')

    def command(self, binary):
        self.reserved()
        require(self.host is None or self.host.poll() is not None, 'previous host still live')
        config = Path(self.plan.profile_dir) / 'sunshine.conf'
        require(config.resolve(strict=True) == config, 'redirected profile')
        ports = [v.strip() for line in config.read_text().splitlines() if '=' in line
                 for k, v in [line.split('=', 1)] if k.strip().lower() == 'port']
        require(ports == [str(PORT)], 'profile must select the reserved HTTP port exactly once')
        stage = self.root if self.host is None else self.root / 'fault-host'
        require(binary.resolve(strict=True) == binary and
                (str(binary) == self.plan.host_exe if self.host is None else binary.parent == stage),
                'unexpected host executable')
        self.path = stage / NAME
        return [str(binary), *self.plan.host_launch_args]

    def bind(self, process, command, digest):
        require(process.args == command and command[1:] == self.plan.host_launch_args, 'host launch arguments changed')
        self.host = process
        self.bound = replace(self.plan, host_exe=command[0], build_sha=digest, host_pid=process.pid,
                             host_started_unix_ms=started(process, command[0]))
        require(sha256(Path(command[0])) == digest, 'host executable differs from the selected build')
        save(self.path, self.bound)

    def pending(self):
        self.reserved()
        require(self.host.poll() is None and load(self.path) == self.bound, 'host exited or manifest changed')
        missing = missing_bindings(self.bound)
        require(self.host.poll() is None, 'host exited during the ownership check')
        return missing

    def live(self):
        missing = self.pending()
        require(not missing, 'missing host bindings: ' + ', '.join(sorted(missing)))
        return self.bound

    def paired(self, folder):
        host = self.live()
        child = load(folder / NAME)
        require(replace(child, client_pid=None, client_started_unix_ms=None, client_launch_args=[]) == host
                and child.client_launch_args[1:] == ['hevc', '1920', '1080', '60', '8', '20000', '4'],
                'wrong pairing receiver')
        receipt = read(folder / 'receiver-exit.json')
        require(receipt == exit_record(child, 'client', 0) and all(type(v) is int for v in receipt.values()),
                'unconfirmed pairing receiver exit')


def pairing_host(folder, env, expected=None):
    """Interop must keep the original host throughout pairing and receiver startup."""
    host = load(folder.parent / NAME)
    require(expected is None or host == expected, 'pairing host changed')
    require(folder.name == 'pair' and
            Path(host.profile_dir) == folder.parent / 'config' and host.host_pid and host.host_started_unix_ms and
            replace(host, host_pid=None, host_started_unix_ms=None) == load(folder.parent / 'reservation.json') and
            is_pid_alive(host.host_pid) and probe_process_started_unix_ms(host.host_pid) == host.host_started_unix_ms,
            'stale pairing host')
    check_route(env, host.client_exe, host.run_id)
    require(not missing_bindings(host), 'pairing host is missing listeners')
    return host


def check_route(env, executable, run_id):
    require(env.get('RUBYLIGHT_RUN_ID') == run_id and env.get('BUTTERPOLLO_TEST_HOST') == '127.0.0.1'
            and env.get('BUTTERPOLLO_TEST_PORT') == str(PORT)
            and env.get('BUTTERPOLLO_TEST_CLIENT_EXE') == str(executable)
            and not env.get('BUTTERPOLLO_TEST_CLIENT_HOST') and not env.get('BUTTERPOLLO_TEST_RTSS_PROFILE'),
            'wrong receiver route or unexpected relay or reconnect')


def check_url(url):
    endpoint = '127.0.0.1:' + str(derive_host_ports(PORT)['rtsp'])
    require(url in ('rtsp://' + endpoint, 'rtspenc://' + endpoint), 'unexpected RTSP endpoint')


def bind_receiver(folder, host, process, command):
    require(process.args == command, 'unexpected receiver invocation')
    stamp = started(process, command[0])
    child = replace(host, client_pid=process.pid, client_exe=command[0], client_started_unix_ms=stamp,
                    client_launch_args=command[1:])
    save(folder / NAME, child)
    return child


def exit_record(manifest, role, code):
    return dict(pid=getattr(manifest, role + '_pid'), started_unix_ms=getattr(manifest, role + '_started_unix_ms'),
                exit_code=code)


def exited(folder, manifest, process, role='client'):
    code = process.wait(timeout=10)
    record = exit_record(manifest, role, code)
    require(type(code) is int and code == process.returncode and process.pid == record['pid']
            and load(folder / NAME) == manifest, f'{role} exit or manifest mismatch')
    name = 'host-exit.json' if role == 'host' else 'receiver-exit.json'
    with (folder / name).open('x') as out:
        json.dump(record, out)


def finish_pairing(folder, child, process):
    """interop owns the actual receiver handle. The soak owns the enclosing job."""
    from gpu_hang import EXIT_GPU_HANG, exit_hang_process
    try:
        if process.poll() is None:
            process.kill()
        if child is not None:
            exited(folder, child, process)
        else:
            process.wait(timeout=10)
    finally:
        if process.returncode == EXIT_GPU_HANG:
            exit_hang_process(hard_exit=True)
