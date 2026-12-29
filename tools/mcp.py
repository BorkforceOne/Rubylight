"""Reproducible build, staging, doctor, launcher, one-shot RPC, and config helper for `rubylight-mcp`.

usage: python3 tools/mcp.py build [--release|--debug] [--incremental] [--install-dir DIR] [--json]
       python3 tools/mcp.py doctor [--manifest PATH] [--json] [--build] [--install-dir DIR] [--staged-path PATH]
       python3 tools/mcp.py run [--dev] [--target auto|desktop|nightjar|host] [--manifest PATH] [--install-dir DIR] [--staged-path PATH] [-- <extra args>]
       python3 tools/mcp.py tools [--dev] [--target auto|desktop|nightjar|host] [--manifest PATH] [--install-dir DIR] [--staged-path PATH] [--ssh HOST --remote-bin PATH] [--remote-shell auto|posix|cmd|powershell] [--timeout SEC] [--json]
       python3 tools/mcp.py call TOOL [--args JSON|--args-file PATH] [--save-image PATH] [--raw] [--dev] [--target auto|desktop|nightjar|host] [--manifest PATH] [--install-dir DIR] [--staged-path PATH] [--ssh HOST --remote-bin PATH] [--remote-shell auto|posix|cmd|powershell] [--timeout SEC]
       python3 tools/mcp.py print-config [--dev] [--target auto|desktop|nightjar|host] [--manifest PATH] [--staged-path PATH] [--install-dir DIR]

All builds run through `tools/dev.py cargo` (warm `sccache` target pool by
default; pass `--incremental` to opt into a checkout-pinned incremental slot)
so no private target/ cache is left inside the worktree. The resulting binary
is staged outside the leased Cargo target pool to a stable absolute path for
MCP clients.
"""
from __future__ import annotations

import argparse
import base64
import binascii
import hashlib
import json
import math
import os
import pathlib
import queue
import re
import shlex
import shutil
import stat
import subprocess
import sys
import tempfile
import threading
import time

ROOT = pathlib.Path(__file__).resolve().parents[1]
TARGET_CHOICES = ('auto', 'desktop', 'nightjar', 'host')
TARGET_NORMALIZE = {
    'auto': 'auto',
    'desktop': 'nightjar',
    'nightjar': 'nightjar',
    'host': 'host',
}
DEV_TARGET_RE = re.compile(r'dev cargo:\s+target\s+(.+?)\s*$')


def binary_name(platform: str | None = None) -> str:
    """Platform executable filename for `rubylight-mcp`."""
    plat = sys.platform if platform is None else platform
    return 'rubylight-mcp.exe' if plat == 'win32' else 'rubylight-mcp'


def default_install_dir(
    platform: str | None = None,
    env: dict[str, str] | os._Environ[str] | None = None,
) -> pathlib.Path:
    """Stable staging directory outside the leased Cargo target pool."""
    plat = sys.platform if platform is None else platform
    environ = os.environ if env is None else env
    if plat == 'win32':
        local = environ.get('LOCALAPPDATA', '').strip()
        base = pathlib.Path(local) if local else (pathlib.Path.home() / 'AppData' / 'Local')
        return base / 'Rubylight' / 'bin'
    xdg = environ.get('XDG_CACHE_HOME', '').strip()
    base = pathlib.Path(xdg) if xdg else (pathlib.Path.home() / '.cache')
    return base / 'rubylight-build' / 'bin'


def staged_binary_path(
    install_dir: str | pathlib.Path | None = None,
    staged_path: str | pathlib.Path | None = None,
    platform: str | None = None,
    env: dict[str, str] | os._Environ[str] | None = None,
) -> pathlib.Path:
    """Resolve the absolute staged `rubylight-mcp` binary path."""
    if staged_path is not None:
        return pathlib.Path(staged_path).expanduser().resolve()
    directory = (
        pathlib.Path(install_dir).expanduser().resolve()
        if install_dir is not None
        else default_install_dir(platform=platform, env=env).resolve()
    )
    return directory / binary_name(platform=platform)


def normalize_target(target: str) -> str:
    """Normalize wrapper target names (`desktop` -> `nightjar`) for `rubylight-mcp`."""
    if target not in TARGET_NORMALIZE:
        raise ValueError(f"unsupported target '{target}'; expected one of {', '.join(TARGET_CHOICES)}")
    return TARGET_NORMALIZE[target]


def sha256_file(path: pathlib.Path) -> str:
    """Compute lowercase hex SHA-256 digest of a file."""
    digest = hashlib.sha256()
    with path.open('rb') as handle:
        for chunk in iter(lambda: handle.read(65536), b''):
            digest.update(chunk)
    return digest.hexdigest()


def extract_target_dir(text: str) -> pathlib.Path | None:
    """Extract the leased Cargo target directory printed by `tools/dev.py cargo`."""
    found: pathlib.Path | None = None
    for line in text.splitlines():
        match = DEV_TARGET_RE.search(line)
        if match:
            found = pathlib.Path(match.group(1).strip())
    return found


def stage_binary(source: pathlib.Path, destination: pathlib.Path) -> tuple[pathlib.Path, str]:
    """Atomically copy `source` to `destination` and return `(destination, sha256)`."""
    if not source.is_file():
        raise FileNotFoundError(f'built binary not found: {source}')
    destination = destination.resolve()
    destination.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp_name = tempfile.mkstemp(prefix='.rubylight-mcp-', suffix='.tmp', dir=destination.parent)
    tmp_path = pathlib.Path(tmp_name)
    try:
        os.close(fd)
        shutil.copy2(source, tmp_path)
        if sys.platform != 'win32':
            mode = tmp_path.stat().st_mode
            tmp_path.chmod(mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
        os.replace(tmp_path, destination)
    except BaseException:
        tmp_path.unlink(missing_ok=True)
        raise
    return destination, sha256_file(destination)


def build_and_stage(
    release: bool = True,
    incremental: bool = False,
    install_dir: str | pathlib.Path | None = None,
    root: pathlib.Path = ROOT,
    emit_json: bool = False,
) -> tuple[int, dict[str, object] | None]:
    """Build `rubylight-mcp` via `tools/dev.py cargo` and stage it."""
    cargo_cmd = [
        sys.executable,
        str(root / 'tools' / 'dev.py'),
        'cargo',
    ]
    if incremental:
        cargo_cmd.append('--incremental')
    cargo_cmd += ['--', 'build']
    if release:
        cargo_cmd.append('--release')
    cargo_cmd.extend(['-p', 'rubylight-mcp'])

    target_dir: pathlib.Path | None = None
    proc = subprocess.Popen(
        cargo_cmd,
        cwd=root,
        stdout=sys.stderr,
        stderr=subprocess.PIPE,
        text=True,
        encoding='utf-8',
        errors='replace',
    )
    assert proc.stderr is not None
    try:
        for line in proc.stderr:
            sys.stderr.write(line)
            sys.stderr.flush()
            parsed = extract_target_dir(line)
            if parsed is not None:
                target_dir = parsed
        rc = proc.wait()
    except KeyboardInterrupt:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()
        return 130, None

    if rc != 0:
        return rc, None
    if target_dir is None:
        print('error: tools/dev.py cargo succeeded but did not report a target directory', file=sys.stderr)
        return 1, None

    profile_dir = 'release' if release else 'debug'
    built = target_dir / profile_dir / binary_name()
    dest = staged_binary_path(install_dir=install_dir)
    try:
        staged, digest = stage_binary(built, dest)
    except OSError as exc:
        print(f'error: failed to stage binary: {exc}', file=sys.stderr)
        return 1, None

    info: dict[str, object] = {
        'profile': profile_dir,
        'source': str(built),
        'staged_path': str(staged),
        'sha256': digest,
    }
    if emit_json:
        print(json.dumps(info, indent=2))
    else:
        print(f'staged: {staged}')
        print(f'sha256: {digest}')
    return 0, info


def build_doctor_command(
    staged: pathlib.Path,
    manifest: str | pathlib.Path | None = None,
    emit_json: bool = False,
) -> list[str]:
    """Construct `<staged> --doctor ...` invocation."""
    cmd = [str(staged), '--doctor']
    if manifest is not None:
        cmd.extend(['--manifest', str(pathlib.Path(manifest).expanduser().resolve())])
    if emit_json:
        cmd.append('--json')
    return cmd


def build_run_command(
    staged: pathlib.Path,
    dev: bool = False,
    target: str = 'auto',
    manifest: str | pathlib.Path | None = None,
    extra_args: list[str] | tuple[str, ...] = (),
) -> list[str]:
    """Construct `<staged>` stdio launcher invocation."""
    normalized = normalize_target(target)
    cmd = [str(staged), '--target', normalized]
    if dev:
        cmd.append('--dev')
    if manifest is not None:
        cmd.extend(['--manifest', str(pathlib.Path(manifest).expanduser().resolve())])
    cmd.extend(extra_args)
    return cmd


REMOTE_SHELL_CHOICES = ('auto', 'posix', 'cmd', 'powershell')
MAX_RPC_BODY_BYTES = 64 * 1024 * 1024
_SIMPLE_WIN_TOKEN_RE = re.compile(r'^[A-Za-z0-9_./:\\-]+$')
_CMD_META_RE = re.compile(r'[\s&|<>()^;,=]')


def _is_windows_remote_bin(remote_bin: str) -> bool:
    """Heuristic for Windows remote binary paths when `--remote-shell auto` is used."""
    return (
        '\\' in remote_bin
        or (len(remote_bin) >= 2 and remote_bin[1] == ':' and remote_bin[0].isalpha())
        or remote_bin.lower().endswith('.exe')
    )


def _quote_cmd_arg(arg: str) -> str:
    """Quote an argument for Windows `cmd.exe` + `CommandLineToArgvW`."""
    # `cmd.exe` cannot escape `"` inside quotes without breaking out of quote mode.
    if any(ch in arg for ch in ('\r', '\n', '\x00', '"', '%', '!')):
        raise ValueError(f'unsafe character for Windows cmd.exe remote argument: {arg!r}')
    if arg and not _CMD_META_RE.search(arg):
        return arg
    # Double trailing backslashes before the closing quote for CommandLineToArgvW.
    trailing = len(arg) - len(arg.rstrip('\\'))
    return '"' + arg + ('\\' * trailing) + '"'


def _quote_powershell_arg(arg: str) -> str:
    """Quote an argument as a PowerShell single-quoted literal."""
    if any(ch in arg for ch in ('\r', '\n', '\x00')):
        raise ValueError(f'unsafe control character in PowerShell remote argument: {arg!r}')
    return "'" + arg.replace("'", "''") + "'"


def build_ssh_command(
    host: str,
    remote_bin: str,
    dev: bool = False,
    target: str = 'auto',
    manifest: str | pathlib.Path | None = None,
    extra_args: list[str] | tuple[str, ...] = (),
    remote_shell: str = 'auto',
) -> list[str]:
    """Construct a non-interactive SSH stdio launcher for a remote `rubylight-mcp`."""
    if remote_shell not in REMOTE_SHELL_CHOICES:
        raise ValueError(
            f"unsupported remote_shell '{remote_shell}'; expected one of {', '.join(REMOTE_SHELL_CHOICES)}"
        )
    normalized = normalize_target(target)
    remote_tokens = [remote_bin, '--target', normalized]
    if dev:
        remote_tokens.append('--dev')
    if manifest is not None:
        remote_tokens.extend(['--manifest', str(manifest)])
    remote_tokens.extend(extra_args)

    shell = remote_shell
    if shell == 'auto':
        shell = 'cmd' if _is_windows_remote_bin(remote_bin) else 'posix'

    if shell == 'posix':
        remote_cmd = ' '.join(shlex.quote(tok) for tok in remote_tokens)
    elif shell == 'powershell':
        remote_cmd = '& ' + ' '.join(_quote_powershell_arg(tok) for tok in remote_tokens)
    else:
        # Simple unquoted Windows paths work identically under both cmd.exe and PowerShell.
        if all(_SIMPLE_WIN_TOKEN_RE.match(tok) for tok in remote_tokens):
            remote_cmd = ' '.join(remote_tokens)
        else:
            remote_cmd = ' '.join(_quote_cmd_arg(tok) for tok in remote_tokens)

    return [
        'ssh',
        '-T',
        '-o',
        'BatchMode=yes',
        '-o',
        'ConnectTimeout=5',
        '--',
        host,
        remote_cmd,
    ]


class McpRpcError(RuntimeError):
    """Transport, protocol, or timeout failure from a one-shot stdio MCP invocation."""

    def __init__(self, message: str, exit_code: int = 2) -> None:
        super().__init__(message)
        self.exit_code = exit_code


def _read_jsonrpc_messages(stream, out_queue: queue.Queue[tuple[str, object]]) -> None:
    """Read NDJSON or Content-Length-framed JSON-RPC objects from a binary pipe."""
    try:
        while True:
            raw_line = stream.readline()
            if not raw_line:
                out_queue.put(('eof', None))
                return
            stripped = raw_line.strip()
            if not stripped:
                continue
            if stripped[:1] in (b'{', b'['):
                payload = stripped.decode('utf-8', errors='replace')
            elif b':' in stripped:
                content_length: int | None = None
                cur = raw_line
                while True:
                    if not cur:
                        out_queue.put(('eof', None))
                        return
                    if cur in (b'\r\n', b'\n'):
                        break
                    if b':' not in cur:
                        out_queue.put(('error', f'malformed MCP header line: {cur[:120]!r}'))
                        return
                    hdr_name, hdr_val = cur.split(b':', 1)
                    if hdr_name.strip().lower() == b'content-length':
                        try:
                            content_length = int(hdr_val.strip())
                        except ValueError:
                            out_queue.put(('error', f'invalid Content-Length header: {hdr_val.strip()!r}'))
                            return
                    cur = stream.readline()
                if content_length is None:
                    out_queue.put(('error', 'MCP header block missing Content-Length'))
                    return
                if content_length <= 0 or content_length > MAX_RPC_BODY_BYTES:
                    out_queue.put(('error', f'invalid Content-Length value: {content_length}'))
                    return
                body = stream.read(content_length)
                if len(body) < content_length:
                    out_queue.put(('eof', None))
                    return
                payload = body.decode('utf-8', errors='replace')
            else:
                payload = stripped.decode('utf-8', errors='replace')
            try:
                msg = json.loads(payload)
            except json.JSONDecodeError as exc:
                out_queue.put(('error', f'invalid JSON-RPC line: {exc}: {payload[:120]}'))
                return
            out_queue.put(('msg', msg))
    except (OSError, ValueError):
        out_queue.put(('eof', None))
    except Exception as exc:  # pragma: no cover - defensive pipe teardown
        out_queue.put(('error', str(exc)))


def _is_matching_response(value: dict[str, object], expected_id: int) -> bool:
    """Return True only for a JSON-RPC response matching integer `expected_id`."""
    msg_id = value.get('id')
    if type(msg_id) is not int or msg_id != expected_id:
        return False
    if 'method' in value:
        return False
    return 'result' in value or 'error' in value


def invoke_stdio_rpc(
    cmd: list[str],
    method: str,
    params: dict[str, object] | None = None,
    timeout: float = 20.0,
) -> dict[str, object]:
    """Perform `initialize` + `notifications/initialized` + one JSON-RPC call over stdio."""
    if not math.isfinite(timeout) or timeout <= 0:
        raise McpRpcError(f'timeout must be a finite positive number, got {timeout}', exit_code=1)
    deadline = time.monotonic() + timeout
    try:
        proc = subprocess.Popen(
            cmd,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
    except OSError as exc:
        raise McpRpcError(f'failed to launch {cmd[0]}: {exc}', exit_code=2) from exc

    assert proc.stdin is not None and proc.stdout is not None and proc.stderr is not None
    msg_queue: queue.Queue[tuple[str, object]] = queue.Queue()
    stderr_chunks: list[bytes] = []

    def _drain_stderr() -> None:
        total = 0
        try:
            while True:
                chunk = proc.stderr.read(4096)
                if not chunk:
                    return
                if total < 16384:
                    stderr_chunks.append(chunk[: 16384 - total])
                    total += len(chunk)
        except (OSError, ValueError):
            return

    reader = threading.Thread(target=_read_jsonrpc_messages, args=(proc.stdout, msg_queue), daemon=True)
    err_reader = threading.Thread(target=_drain_stderr, daemon=True)
    reader.start()
    err_reader.start()

    force_terminate = False

    def _fail_from_process(detail: str) -> None:
        rc = proc.poll()
        if rc is None:
            try:
                rc = proc.wait(timeout=0.5)
            except subprocess.TimeoutExpired:
                rc = None
        err_reader.join(timeout=0.2)
        stderr_text = b''.join(stderr_chunks).decode('utf-8', errors='replace').strip()
        if stderr_text:
            detail = f'{detail} (stderr: {stderr_text})'
        exit_code = 3 if rc == 3 else 2
        raise McpRpcError(detail, exit_code=exit_code)

    def _send(payload: dict[str, object]) -> None:
        data = (json.dumps(payload, separators=(',', ':')) + '\n').encode('utf-8')
        try:
            proc.stdin.write(data)
            proc.stdin.flush()
        except OSError as exc:
            _fail_from_process(f'failed writing JSON-RPC request: {exc}')

    def _wait_id(expected_id: int) -> dict[str, object]:
        nonlocal force_terminate
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                force_terminate = True
                raise McpRpcError(f'timed out after {timeout:.1f}s waiting for `{method}` response', exit_code=2)
            try:
                kind, value = msg_queue.get(timeout=remaining)
            except queue.Empty as exc:
                force_terminate = True
                raise McpRpcError(
                    f'timed out after {timeout:.1f}s waiting for `{method}` response',
                    exit_code=2,
                ) from exc
            if kind == 'msg':
                if not isinstance(value, dict):
                    raise McpRpcError(
                        f'protocol error: expected JSON-RPC object, got {type(value).__name__}',
                        exit_code=2,
                    )
                if _is_matching_response(value, expected_id):
                    return value
                continue
            detail = str(value) if kind == 'error' else 'unexpected EOF from MCP server'
            _fail_from_process(detail)

    def _terminate_child() -> None:
        if proc.poll() is not None:
            return
        try:
            proc.terminate()
        except OSError:
            return
        try:
            proc.wait(timeout=1.0)
        except (subprocess.TimeoutExpired, KeyboardInterrupt):
            try:
                proc.kill()
            except OSError:
                return
            try:
                proc.wait(timeout=1.0)
            except (subprocess.TimeoutExpired, KeyboardInterrupt):
                pass

    try:
        _send({
            'jsonrpc': '2.0',
            'id': 1,
            'method': 'initialize',
            'params': {
                'protocolVersion': '2025-03-26',
                'capabilities': {},
                'clientInfo': {'name': 'rubylight-tools-mcp', 'version': '1'},
            },
        })
        init_resp = _wait_id(1)
        if 'error' in init_resp:
            raise McpRpcError(f"initialize failed: {init_resp['error']}", exit_code=1)
        _send({'jsonrpc': '2.0', 'method': 'notifications/initialized', 'params': {}})
        _send({
            'jsonrpc': '2.0',
            'id': 2,
            'method': method,
            'params': {} if params is None else params,
        })
        return _wait_id(2)
    except BaseException:
        force_terminate = True
        raise
    finally:
        try:
            proc.stdin.close()
        except OSError:
            pass
        if proc.poll() is None:
            if force_terminate:
                _terminate_child()
            else:
                try:
                    proc.wait(timeout=1.5)
                except (subprocess.TimeoutExpired, KeyboardInterrupt):
                    _terminate_child()
        reader.join(timeout=0.2)
        err_reader.join(timeout=0.2)
        if not reader.is_alive():
            try:
                proc.stdout.close()
            except OSError:
                pass
        if not err_reader.is_alive():
            try:
                proc.stderr.close()
            except OSError:
                pass


def build_client_config(
    staged: pathlib.Path,
    dev: bool = False,
    target: str = 'auto',
    manifest: str | pathlib.Path | None = None,
) -> dict[str, object]:
    """Build ready-to-paste MCP client JSON configuration using an absolute staged path."""
    normalized = normalize_target(target)
    base_args = ['--target', normalized]
    if manifest is not None:
        base_args.extend(['--manifest', str(pathlib.Path(manifest).expanduser().resolve())])
    dev_entry: dict[str, object] = {
        'command': str(staged),
        'args': [*base_args, '--dev'],
    }
    if not dev:
        dev_entry['disabled'] = True
    return {
        'mcpServers': {
            'rubylight': {
                'command': str(staged),
                'args': base_args,
            },
            'rubylight-dev': dev_entry,
        }
    }


def _cmd_build(args: argparse.Namespace) -> int:
    release = not args.debug
    rc, _ = build_and_stage(
        release=release,
        incremental=args.incremental,
        install_dir=args.install_dir,
        emit_json=args.json,
    )
    return rc


def _cmd_doctor(args: argparse.Namespace) -> int:
    staged = staged_binary_path(install_dir=args.install_dir, staged_path=args.staged_path)
    if not staged.is_file():
        if args.build:
            rc, _ = build_and_stage(release=True, install_dir=staged.parent, emit_json=False)
            if rc != 0:
                return rc
        else:
            print(
                f'error: staged rubylight-mcp not found at {staged}. '
                'Run `python3 tools/mcp.py build` or pass `--build`.',
                file=sys.stderr,
            )
            return 1
    cmd = build_doctor_command(staged, manifest=args.manifest, emit_json=args.json)
    try:
        completed = subprocess.run(cmd, check=False)
    except KeyboardInterrupt:
        return 130
    except OSError as exc:
        print(f'error: failed to run {staged}: {exc}', file=sys.stderr)
        return 1
    return completed.returncode


def _cmd_run(args: argparse.Namespace) -> int:
    staged = staged_binary_path(install_dir=args.install_dir, staged_path=args.staged_path)
    if not staged.is_file():
        print(
            f'error: staged rubylight-mcp not found at {staged}. '
            'Run `python3 tools/mcp.py build` first.',
            file=sys.stderr,
        )
        return 1
    extra = list(args.extra)
    if extra and extra[0] == '--':
        extra = extra[1:]
    cmd = build_run_command(staged, dev=args.dev, target=args.target, manifest=args.manifest, extra_args=extra)
    try:
        completed = subprocess.run(cmd, check=False)
    except KeyboardInterrupt:
        return 130
    except OSError as exc:
        print(f'error: failed to launch {staged}: {exc}', file=sys.stderr)
        return 1
    return completed.returncode


def _resolve_rpc_command(args: argparse.Namespace) -> list[str] | None:
    """Resolve either a remote SSH command or a local staged `rubylight-mcp` command."""
    if args.ssh is not None:
        host = args.ssh.strip()
        if not host:
            print('error: `--ssh` requires a non-empty host', file=sys.stderr)
            return None
        remote_bin = '' if args.remote_bin is None else args.remote_bin.strip()
        if not remote_bin:
            print('error: `--ssh` requires a non-empty `--remote-bin <path>`', file=sys.stderr)
            return None
        try:
            return build_ssh_command(
                host,
                remote_bin,
                dev=args.dev,
                target=args.target,
                manifest=args.manifest,
                remote_shell=args.remote_shell,
            )
        except ValueError as exc:
            print(f'error: {exc}', file=sys.stderr)
            return None
    if args.remote_bin is not None or args.remote_shell != 'auto':
        print('error: `--remote-bin` and `--remote-shell` require `--ssh <host>`', file=sys.stderr)
        return None
    staged = staged_binary_path(install_dir=args.install_dir, staged_path=args.staged_path)
    if not staged.is_file():
        print(
            f'error: staged rubylight-mcp not found at {staged}. '
            'Run `python3 tools/mcp.py build` first.',
            file=sys.stderr,
        )
        return None
    return build_run_command(staged, dev=args.dev, target=args.target, manifest=args.manifest)


def _validate_timeout(timeout: float) -> bool:
    if not math.isfinite(timeout) or timeout <= 0:
        print(f'error: --timeout must be a finite positive number, got {timeout}', file=sys.stderr)
        return False
    return True


def _cmd_tools(args: argparse.Namespace) -> int:
    if not _validate_timeout(args.timeout):
        return 1
    cmd = _resolve_rpc_command(args)
    if cmd is None:
        return 1
    try:
        resp = invoke_stdio_rpc(cmd, 'tools/list', {}, timeout=args.timeout)
    except KeyboardInterrupt:
        return 130
    except McpRpcError as exc:
        print(f'error: {exc}', file=sys.stderr)
        return exc.exit_code
    if 'error' in resp:
        print(json.dumps(resp['error'], indent=2), file=sys.stderr)
        return 1
    result = resp.get('result')
    if args.json:
        print(json.dumps(result, indent=2))
        return 0
    raw_tools = result.get('tools') if isinstance(result, dict) else None
    tools = raw_tools if isinstance(raw_tools, list) else []
    for item in tools:
        if not isinstance(item, dict):
            continue
        name = item.get('name', '')
        desc = str(item.get('description', '')).splitlines()[0] if item.get('description') else ''
        print(f'{name}: {desc}' if desc else name)
    return 0


def _decode_image_content(item: dict[str, object]) -> tuple[bytes, str]:
    raw_data = item.get('data')
    mime = str(item.get('mimeType') or 'application/octet-stream')
    if raw_data is None or raw_data == '':
        return b'', mime
    if not isinstance(raw_data, str):
        raise ValueError(f'malformed image content: expected base64 string, got {type(raw_data).__name__}')
    try:
        return base64.b64decode(raw_data, validate=True), mime
    except (binascii.Error, ValueError) as exc:
        raise ValueError(f'malformed base64 in image content: {exc}') from exc


def _cmd_call(args: argparse.Namespace) -> int:
    if not _validate_timeout(args.timeout):
        return 1
    if args.args_file is not None:
        try:
            raw_args = pathlib.Path(args.args_file).read_text(encoding='utf-8-sig')
        except (OSError, UnicodeDecodeError) as exc:
            print(f'error: failed reading --args-file: {exc}', file=sys.stderr)
            return 1
    else:
        raw_args = args.args
    try:
        parsed_args = json.loads(raw_args) if raw_args else {}
    except json.JSONDecodeError as exc:
        print(f'error: invalid JSON in --args: {exc}', file=sys.stderr)
        return 1
    if not isinstance(parsed_args, dict):
        print('error: tool arguments must be a JSON object', file=sys.stderr)
        return 1

    cmd = _resolve_rpc_command(args)
    if cmd is None:
        return 1
    try:
        resp = invoke_stdio_rpc(
            cmd,
            'tools/call',
            {'name': args.tool, 'arguments': parsed_args},
            timeout=args.timeout,
        )
    except KeyboardInterrupt:
        return 130
    except McpRpcError as exc:
        print(f'error: {exc}', file=sys.stderr)
        return exc.exit_code
    if 'error' in resp:
        print(json.dumps(resp['error'], indent=2), file=sys.stderr)
        return 1
    result = resp.get('result')
    is_error = isinstance(result, dict) and bool(result.get('isError'))
    raw_content = result.get('content') if isinstance(result, dict) else None
    content = raw_content if isinstance(raw_content, list) else []

    saved_path: pathlib.Path | None = None
    if args.save_image is not None:
        for item in content:
            if isinstance(item, dict) and item.get('type') == 'image':
                try:
                    raw_bytes, _ = _decode_image_content(item)
                    out_path = pathlib.Path(args.save_image).expanduser().resolve()
                    out_path.parent.mkdir(parents=True, exist_ok=True)
                    out_path.write_bytes(raw_bytes)
                    saved_path = out_path
                except (ValueError, OSError) as exc:
                    print(f'error: failed saving --save-image: {exc}', file=sys.stderr)
                    return 1
                break

    if args.raw:
        print(json.dumps(result, indent=2))
        return 1 if is_error else 0

    reported_saved = False
    for item in content:
        if not isinstance(item, dict):
            continue
        kind = item.get('type')
        if kind == 'text':
            print(item.get('text', ''))
        elif kind == 'image':
            try:
                raw_bytes, mime = _decode_image_content(item)
            except ValueError as exc:
                print(f'error: {exc}', file=sys.stderr)
                return 1
            summary: dict[str, object] = {
                'type': 'image',
                'mimeType': mime,
                'bytes': len(raw_bytes),
            }
            if saved_path is not None and not reported_saved:
                summary['saved'] = str(saved_path)
                reported_saved = True
            print(json.dumps(summary))
        else:
            print(json.dumps(item))
    return 1 if is_error else 0


def _cmd_print_config(args: argparse.Namespace) -> int:
    staged = staged_binary_path(install_dir=args.install_dir, staged_path=args.staged_path)
    cfg = build_client_config(staged, dev=args.dev, target=args.target, manifest=args.manifest)
    print(json.dumps(cfg, indent=2))
    return 0


def _add_rpc_target_args(parser: argparse.ArgumentParser) -> None:
    parser.add_argument('--dev', action='store_true', help='Enable Profile B diagnostic tools (`dev_*`).')
    parser.add_argument('--target', choices=TARGET_CHOICES, default='auto', help='Target bridge mode.')
    parser.add_argument('--manifest', help='Isolated RunManifest JSON path (kept verbatim for `--ssh`).')
    parser.add_argument('--install-dir', type=pathlib.Path, help='Override local staging directory.')
    parser.add_argument('--staged-path', type=pathlib.Path, help='Explicit local staged binary path.')
    parser.add_argument('--ssh', help='SSH host alias to invoke a remote `rubylight-mcp` over stdio.')
    parser.add_argument('--remote-bin', help='Remote `rubylight-mcp` executable path (required with `--ssh`).')
    parser.add_argument(
        '--remote-shell',
        choices=REMOTE_SHELL_CHOICES,
        default='auto',
        help='Remote SSH shell quoting mode (default: auto-detect from --remote-bin).',
    )
    parser.add_argument('--timeout', type=float, default=20.0, help='RPC timeout in seconds (default: 20).')


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog='tools/mcp.py',
        description='Build, stage, inspect, invoke, and launch the standalone rubylight-mcp server.',
    )
    sub = parser.add_subparsers(dest='command', required=True)

    p_build = sub.add_parser('build', help='Build rubylight-mcp via tools/dev.py cargo and stage it.')
    mode = p_build.add_mutually_exclusive_group()
    mode.add_argument('--release', action='store_true', default=True, help='Build in release mode (default).')
    mode.add_argument('--debug', action='store_true', help='Build in debug mode.')
    p_build.add_argument('--incremental', action='store_true', help='Opt into a checkout-pinned CARGO_INCREMENTAL=1 slot.')
    p_build.add_argument('--install-dir', type=pathlib.Path, help='Override staging directory.')
    p_build.add_argument('--json', action='store_true', help='Print staged path and SHA-256 as JSON.')
    p_build.set_defaults(func=_cmd_build)

    p_doc = sub.add_parser('doctor', help='Run `<staged> --doctor` against live bridges or an isolated manifest.')
    p_doc.add_argument('--manifest', type=pathlib.Path, help='Isolated RunManifest JSON path.')
    p_doc.add_argument('--json', action='store_true', help='Pass --json through to --doctor.')
    p_doc.add_argument('--build', action='store_true', help='Build and stage first if binary is missing.')
    p_doc.add_argument('--install-dir', type=pathlib.Path, help='Override staging directory.')
    p_doc.add_argument('--staged-path', type=pathlib.Path, help='Explicit staged binary path.')
    p_doc.set_defaults(func=_cmd_doctor)

    p_run = sub.add_parser('run', help='Launch the staged rubylight-mcp binary with inherited stdio.')
    p_run.add_argument('--dev', action='store_true', help='Enable Profile B diagnostic tools (`dev_*`).')
    p_run.add_argument('--target', choices=TARGET_CHOICES, default='auto', help='Target bridge mode.')
    p_run.add_argument('--manifest', type=pathlib.Path, help='Isolated RunManifest JSON path.')
    p_run.add_argument('--install-dir', type=pathlib.Path, help='Override staging directory.')
    p_run.add_argument('--staged-path', type=pathlib.Path, help='Explicit staged binary path.')
    p_run.add_argument('extra', nargs=argparse.REMAINDER, help='Extra arguments after `--`.')
    p_run.set_defaults(func=_cmd_run)

    p_tools = sub.add_parser('tools', help='List available MCP tools on demand over stdio (zero startup schema cost).')
    _add_rpc_target_args(p_tools)
    p_tools.add_argument('--json', action='store_true', help='Print raw tools/list JSON.')
    p_tools.set_defaults(func=_cmd_tools)

    p_call = sub.add_parser('call', help='Invoke one MCP tool on demand over stdio without an always-on MCP client.')
    p_call.add_argument('tool', help='MCP tool name (e.g. session_status, screen_capture, dev_logs).')
    args_group = p_call.add_mutually_exclusive_group()
    args_group.add_argument('--args', default='{}', help='JSON object of tool arguments (default: `{}`).')
    args_group.add_argument('--args-file', type=pathlib.Path, help='Read JSON object of tool arguments from file.')
    p_call.add_argument('--save-image', type=pathlib.Path, help='Write the first returned ImageContent payload to PATH.')
    p_call.add_argument('--raw', action='store_true', help='Print the raw MCP tools/call result JSON.')
    _add_rpc_target_args(p_call)
    p_call.set_defaults(func=_cmd_call)

    p_cfg = sub.add_parser('print-config', help='Print MCP client JSON config using the exact staged path.')
    p_cfg.add_argument('--dev', action='store_true', help='Enable the `rubylight-dev` entry in output.')
    p_cfg.add_argument('--target', choices=TARGET_CHOICES, default='auto', help='Target bridge mode.')
    p_cfg.add_argument('--manifest', type=pathlib.Path, help='Isolated RunManifest JSON path.')
    p_cfg.add_argument('--install-dir', type=pathlib.Path, help='Override staging directory.')
    p_cfg.add_argument('--staged-path', type=pathlib.Path, help='Explicit staged binary path.')
    p_cfg.set_defaults(func=_cmd_print_config)

    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    return int(args.func(args))


if __name__ == '__main__':
    raise SystemExit(main())
