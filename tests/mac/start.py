#!/usr/bin/env python3
"""Start a built host on macOS with a private profile and use it as a client would.

usage: start.py HOST_EXE [--port 42589]

Needs requests and cryptography, and the console built with `RUBYLIGHT_TARGET=macos npm run build` in rust/web.
It binds to loopback, writes only to a temporary folder, and stops the one process it started. It starts no
stream, so it needs no permission and leaves the screen asleep; stream.py does that.
"""
import argparse, hashlib, json, os, pathlib, signal, socket, subprocess, sys, tempfile, time, uuid
import io, zipfile
import requests

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'tests/linux'))
from gamestream import Client  # noqa: E402

USER, PASSWORD = 'test', 'rust-smoke-only'


def write_profile(folder, port):
    folder.mkdir(mode=0o700)
    (folder / 'sunshine.conf').write_text(f'port = {port}\nupnp = false\nenable_discovery = false\nupdates = off\n'
                                         'virtual_display_mode = shared\n')
    salt = os.urandom(8).hex()
    digest = hashlib.sha256((PASSWORD + salt).encode()).digest()[::-1].hex().upper()
    # macOS remembers every virtual display it has seen, so all runs show it the same one.
    display = str(uuid.uuid5(uuid.NAMESPACE_DNS, f'rubylight-test-{port}'))
    (folder / 'sunshine_state.json').write_text(json.dumps({'username': USER, 'salt': salt, 'password': digest,
                                                            'root': {'shared_virtual_display_guid': display}}))


def start(exe, profile, port, log):
    began = time.monotonic()
    host = subprocess.Popen([exe, '--config-dir', str(profile), '--assets', str(ROOT / 'rust/web/dist'),
                             '--bind', '127.0.0.1', '--no-tray'], stdout=log, stderr=subprocess.STDOUT)
    return wait_ready(host, port, began)


def wait_ready(host, port, began):
    try:
        while time.monotonic() - began < 20:
            if host.poll() is not None:
                raise RuntimeError(f'the host exited with {host.returncode} while starting')
            try:
                requests.get(f'https://127.0.0.1:{port + 1}/api/csrf-token', verify=False, timeout=2)
                return host, time.monotonic() - began
            except requests.RequestException:
                time.sleep(.05)
        raise RuntimeError('the host did not answer within 20 s')
    except BaseException:
        host.kill(); host.wait(); raise


def stop(host):
    began = time.monotonic(); host.send_signal(signal.SIGTERM)
    try: code = host.wait(15)
    except subprocess.TimeoutExpired:
        host.kill(); host.wait(); raise RuntimeError('the host ignored SIGTERM for 15 s')
    if code not in (0, -signal.SIGTERM): raise RuntimeError(f'the host stopped with {code}')
    return time.monotonic() - began


def owner(port):
    """The signed-in console: a function that enters a PIN, and the session itself."""
    web = f'https://127.0.0.1:{port + 1}'
    s = requests.Session(); s.verify = False
    s.headers['X-CSRF-Token'] = s.get(web + '/api/csrf-token', timeout=5).json()['csrf_token']
    r = s.post(web + '/api/auth/login', json={'username': USER, 'password': PASSWORD}, timeout=10); r.raise_for_status()
    s.headers['X-CSRF-Token'] = r.json()['csrf_token']

    def enter(pin):
        waiting = s.get(web + '/api/clients/pending', timeout=5).json()['requests']
        if not waiting: return False
        r = s.post(web + '/api/pin', json={'pin': pin, 'name': 'mac-start-check', 'uniqueid': waiting[0]['uniqueid']}, timeout=10)
        r.raise_for_status(); return True
    return web, s, enter


def support_bundle(profile, web, console):
    # Only the temporary profile. Confirm that the download is readable after
    # unlink and that the redactor handles home paths, addresses and paired names.
    with (profile / 'logs/butterpollo.log').open('a') as log:
        log.write(f'\nprivacy fixture: {pathlib.Path.home()}/Applications mac-start-check 10.77.88.99\n')
    response = console.get(web + '/api/logs/export_crash', timeout=10)
    response.raise_for_status()
    with zipfile.ZipFile(io.BytesIO(response.content)) as archive:
        assert not any(name.endswith(('.key', '.pem', '.dmp')) for name in archive.namelist())
        text = archive.read('logs/butterpollo.log')
        assert b'privacy fixture' in text and b'[home]/Applications' in text
        for private in (os.fsencode(pathlib.Path.home()), b'mac-start-check', b'10.77.88.99', PASSWORD.encode()):
            assert private not in text, 'support download disclosed a private value'
    print('PASS private support bundle downloaded and redacted')


def main():
    p = argparse.ArgumentParser(); p.add_argument('exe'); p.add_argument('--port', type=int, default=42589)
    a = p.parse_args(); exe = str(pathlib.Path(a.exe).resolve(strict=True))
    target = ROOT / 'rust/web/dist/.rubylight-target'
    if not target.is_file() or target.read_text().strip() != 'macos':
        sys.exit('build the console first: RUBYLIGHT_TARGET=macos npm run build, in rust/web')
    with tempfile.TemporaryDirectory(prefix='rl-start-') as work:
        work = pathlib.Path(work); profile = work / 'config'; write_profile(profile, a.port); log = work / 'host.log'
        with (profile / 'sunshine.conf').open('a') as config:
            config.write(f'webrtc_server = true\nwebrtc_port = {a.port + 40}\nwebrtc_media_port = {a.port + 41}\n')
        with log.open('w') as out:
            host = None
            try:
                host, took = start(exe, profile, a.port, out); print(f'started in {took:.2f} s')
                web, console, enter = owner(a.port)
                page = console.get(web + '/', timeout=5)
                assert page.ok and '<html' in page.text.lower(), f'console page: {page.status_code}'
                assert requests.get(web + '/api/config', verify=False, timeout=5).status_code in (401, 403), 'the console answers without a password'
                config = console.get(web + '/api/config', timeout=5); config.raise_for_status()
                print('console: page, sign-in and settings answer')
                client = Client(work / 'client', a.port); client.pair(enter); info = client.info()
                codecs = int(info.findtext('ServerCodecModeSupport') or 0); apps = client.apps()
                print(f"paired with {info.findtext('hostname')!r}, codecs {codecs}, apps {sorted(apps)}")
                assert info.findtext('PairStatus') == '1' and apps
                assert codecs & 0x101 == 0x101, 'every Apple silicon Mac encodes H.264 and HEVC'
                open_files = [f.name for f in profile.rglob('*') if f.is_file() and f.suffix in ('.pem', '.key') and f.stat().st_mode & 0o077]
                assert not open_files, f'others may read {open_files}'
                support_bundle(profile, web, console)
                play = requests.get(f'https://127.0.0.1:{a.port + 2}/play/', verify=False, timeout=5)
                assert play.ok and '<html' in play.text.lower(), 'browser play page missing'
                assert not any(w['code'] == 'guest_port' for w in console.get(web + '/api/meta', timeout=5).json()['warnings'])
                print(f'stopped in {stop(host):.2f} s')
                with socket.create_server(('127.0.0.1', a.port + 2)):
                    host, took = start(exe, profile, a.port, out)
                    web, console, _ = owner(a.port)
                    warnings = console.get(web + '/api/meta', timeout=5).json()['warnings']
                    assert any(w['code'] == 'guest_port' for w in warnings), 'busy guest port went unreported'
                    print('PASS play page served, occupied guest port reported and console still usable')
                assert client.info().findtext('PairStatus') == '1', 'the pairing was lost'
                print(f'restarted in {took:.2f} s, still paired'); stop(host); host = None
            except BaseException:
                out.flush(); print('--- end of the host log\n' + '\n'.join(log.read_text(errors='replace').splitlines()[-60:]), file=sys.stderr); raise
            finally:
                if host and host.poll() is None: host.kill(); host.wait()
        text = log.read_text(errors='replace') + ''.join(f.read_text(errors='replace') for f in profile.rglob('*.log'))
        assert 'panicked' not in text, 'a thread panicked:\n' + '\n'.join(l for l in text.splitlines() if 'panicked' in l)
        print('warnings and errors in the log:'); print('\n'.join(sorted({l[l.find(' '):][:260] for l in text.splitlines() if ' WARN ' in l or ' ERROR ' in l})) or '  none')


if __name__ == '__main__': main()
