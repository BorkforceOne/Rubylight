#!/usr/bin/env python3
"""End-to-end streams on macOS: a private host on loopback, driven by rust/tests/interop.py with a decoding client.

usage: stream.py HOST_EXE CLIENT_EXE [--codec h264] [--mode 1920x1080x60] [--seconds 10] [--config KEY=VALUE]

CLIENT_EXE is nightjar-cli, built from client/protocol with `--features ffmpeg`. It wakes the Mac's screen. The Mac
has to be unlocked, and the program this runs from (a terminal) needs Screen Recording. A window that changes with
every refresh (motion.m) keeps the pictures coming; the host's own settings and other running hosts stay untouched.

With --slot PATH the launcher holds its lock for the whole test, stages the build and opens the signed app.
The app itself must have Screen Recording permission. The launcher prints "pid N" and waits for it to exit.
"""
import argparse, os, pathlib, re, signal, subprocess, sys, tempfile, time
import requests, urllib3
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from start import ROOT, start, stop, wait_ready, write_profile  # noqa: E402
urllib3.disable_warnings(urllib3.exceptions.InsecureRequestWarning)


def cpu(pid):
    """Seconds of processor time a process has used."""
    parts = [float(p) for p in subprocess.check_output(['ps', '-o', 'cputime=', '-p', str(pid)], text=True).strip().split(':')]
    return sum(p * 60 ** i for i, p in enumerate(reversed(parts)))


class SlotHost:
    """The launcher waits for the app, but only the app may be signalled."""
    def __init__(self, launcher, profile, log):
        self.launcher = subprocess.Popen(
            [launcher, 'run', '180', log.name, '--config-dir', str(profile), '--bind', '127.0.0.1', '--no-tray'],
            stdout=subprocess.PIPE, text=True)
        line = self.launcher.stdout.readline().strip()
        match = re.fullmatch(r'pid ([1-9]\d*)', line)
        if not match:
            raise RuntimeError(f'launcher did not report a host pid: {line!r}')
        self.pid = int(match[1])
        self.profile = profile
        if not self.owns_profile():
            raise RuntimeError('launcher reported a process outside this test profile')

    def owns_profile(self):
        command = subprocess.run(['ps', '-ww', '-p', str(self.pid), '-o', 'command='],
                                 capture_output=True, text=True, check=False)
        return command.returncode == 0 and f'--config-dir {self.profile} ' in command.stdout

    def send_signal(self, sig):
        if self.owns_profile():
            os.kill(self.pid, sig)

    def kill(self):
        self.send_signal(signal.SIGKILL)

    def poll(self):
        return self.launcher.poll()

    @property
    def returncode(self):
        return self.launcher.returncode

    def wait(self, timeout=None):
        return self.launcher.wait(timeout)


def main():
    p = argparse.ArgumentParser(); p.add_argument('exe'); p.add_argument('client')
    p.add_argument('--codec', action='append'); p.add_argument('--mode', action='append'); p.add_argument('--config', action='append', default=[])
    p.add_argument('--seconds', type=int, default=10); p.add_argument('--bitrate', type=int, default=30000)
    p.add_argument('--port', type=int, default=42689); p.add_argument('--min-fps-share', type=float, default=.9)
    p.add_argument('--keep', type=pathlib.Path, help='an empty or new folder for the logs')
    p.add_argument('--slot', type=pathlib.Path, help='signed app launcher with lock, stage and run commands')
    checks = p.add_mutually_exclusive_group()
    checks.add_argument('--curtain', action='store_true', help='briefly black out local screens and verify the client picture (needs ffmpeg)')
    checks.add_argument('--browser', action='store_true', help='console playback with Playwright, Chromium and afplay')
    checks.add_argument('--relaunch', action='store_true', help='five instant same-size and resized launches, app switch and shutdown')
    checks.add_argument('--short', action='store_true', help='reconnect, resize, replay, quit, restart and crash recovery (needs ffmpeg)')
    a = p.parse_args(); failed = 0
    if a.curtain:
        if not a.slot:
            p.error('--curtain requires the signed app slot')
        a.config.append('privacy_curtain_mode=blank')
    if a.short:
        a.config.append('dvr_enabled=true')
    if a.relaunch:
        # The two fixtures have no commands or outside processes to replace.
        a.config.append('remote_takeover_confirm=never')
    if a.browser:
        a.config.extend(['webrtc_server=true', f'webrtc_port={a.port + 40}', f'webrtc_media_port={a.port + 41}'])
    if a.slot:
        # lockf may fork. Pass the marker through env to the child, never to the invoking shell.
        if os.environ.pop('RUBYLIGHT_STREAM_LOCK', None) != 'held':
            os.execv(a.slot, [str(a.slot), 'lock', '/usr/bin/env', 'RUBYLIGHT_STREAM_LOCK=held',
                              sys.executable, *sys.argv])
    # The lock screen covers the moving window and stutters once a second.
    if b'CGSSessionScreenIsLocked' in subprocess.check_output(['ioreg', '-n', 'Root', '-d1', '-a']): sys.exit('unlock the Mac first')
    work = a.keep or pathlib.Path(tempfile.mkdtemp(prefix='rl-stream-')); work.mkdir(parents=True, exist_ok=True); work = work.resolve()
    motion = work / 'motion'
    subprocess.run(['cc', '-fobjc-arc', '-O2', '-framework', 'AppKit', '-framework', 'QuartzCore', '-framework', 'CoreAudio', str(pathlib.Path(__file__).with_name('motion.m')), '-o', str(motion)], check=True)
    profile = work / 'config'; write_profile(profile, a.port)
    if a.relaunch:
        (profile / 'apps.json').write_text('{"apps":[{"name":"Desktop","cmd":""},{"name":"Second","cmd":""}]}')
    # The host keeps the first of two equal keys, so a given value has to replace the profile's own.
    conf = profile / 'sunshine.conf'
    values = dict(re.split(r'\s*=\s*', line, maxsplit=1) for line in [*conf.read_text().splitlines(), *a.config])
    conf.write_text(''.join(f'{key} = {value}\n' for key, value in values.items()))
    log = work / 'host.log'; print('logs in', work, flush=True)
    with log.open('w') as out:
        exe = pathlib.Path(a.exe).resolve(strict=True)
        if a.slot:
            subprocess.run([a.slot, 'stage', exe, ROOT / 'rust/web/dist'], check=True)

        def launch_host():
            if a.slot:
                began = time.monotonic()
                return wait_ready(SlotHost(a.slot, profile, out), a.port, began)[0]
            return start(exe, profile, a.port, out)[0]

        if a.curtain or a.short or a.relaunch or a.browser:
            if a.curtain or a.short or a.relaunch:
                from lifecycle import exercise
            else:
                from browser import exercise
            probe = [work / 'hover.ok'] if a.browser else []
            with subprocess.Popen([str(motion), *probe]) as moving:
                try:
                    exercise(a, work, launch_host, motion)
                finally:
                    moving.kill()
            return
        host = launch_host()
        moving = None
        try:
            moving = subprocess.Popen([str(motion)])
            for codec in a.codec or ['h264', 'hevc']:
                for mode in a.mode or ['1920x1080x60']:
                    w, h, fps = mode.split('x'); case = work / f'{codec}-{mode}'; case.mkdir()
                    env = dict(os.environ, BUTTERPOLLO_TEST_HOST='127.0.0.1', BUTTERPOLLO_TEST_PORT=str(a.port), BUTTERPOLLO_TEST_MATCH_DISPLAY='1',
                               BUTTERPOLLO_TEST_CLIENT_EXE=str(pathlib.Path(a.client).resolve(strict=True)), BUTTERPOLLO_TEST_TIMING_CSV=str(case / 'frames.csv'),
                               BUTTERPOLLO_TEST_MIN_FPS=str(round(int(fps) * a.min_fps_share)), BUTTERPOLLO_TEST_FIRST_FRAME=str(case / 'first.yuv'))
                    used, began = cpu(host.pid), time.monotonic()
                    run = subprocess.run([sys.executable, str(ROOT / 'rust/tests/interop.py'), str(case), codec, w, h, fps, str(a.seconds), str(a.bitrate), '4'],
                                         env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=a.seconds + 90)
                    (case / 'interop.log').write_text(run.stdout); alive = host.poll() is None
                    ok = run.returncode == 0 and alive; failed += not ok
                    load = round((cpu(host.pid) - used) / (time.monotonic() - began) * 100) if alive else None
                    print(f"{'PASS' if ok else 'FAIL'} {codec} {mode}, host CPU {load}% of one core", flush=True)
                    print('\n'.join(run.stdout.splitlines()[-25:]), flush=True)
                    if not alive: raise RuntimeError(f'the host ended with {host.returncode}')
            print(f'stopped in {stop(host):.2f} s')
        finally:
            if moving: moving.kill(); moving.wait()
            # Asked to end, it puts the Mac's sound output back.
            try:
                if host.poll() is None: stop(host)
            finally:
                if (profile / 'audio-recovery.json').exists():
                    print(f'the sound output was not put back; start the host once with --config-dir {profile}', file=sys.stderr)
    text = log.read_text(errors='replace') + ''.join(f.read_text(errors='replace') for f in profile.rglob('*.log'))
    print('warnings and errors in the log:'); print('\n'.join(sorted({re.sub(r'^\S+\s+', '', l)[:300] for l in text.splitlines() if ' WARN ' in l or ' ERROR ' in l or 'panicked' in l})) or '  none')
    sys.exit(bool(failed))


if __name__ == '__main__': main()
