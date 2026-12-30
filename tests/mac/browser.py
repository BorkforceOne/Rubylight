"""Exercise the console in real Chromium through its own Stream page."""
import math
import struct
import subprocess
import time
import wave
from start import ROOT, stop


def exercise(args, work, launch_host, motion):
    # A quiet, synthetic calibration signal. Play only while the host has
    # already muted its speakers. No changes to the user's volume or route.
    tone = work / 'tone.wav'
    with wave.open(str(tone), 'wb') as sound:
        sound.setparams((1, 2, 48000, 0, 'NONE', ''))
        cycle = b''.join(struct.pack('<h', int(2000 * math.sin(i * math.tau / 120))) for i in range(120))
        sound.writeframes(cycle * 400 * (args.seconds + 4))
    url = f'https://127.0.0.1:{args.port + 1}'
    for codec in args.codec or ['h264']:
        label = {'h264': 'H.264', 'hevc': 'HEVC'}[codec]
        host = launch_host()
        player = None
        try:
            ready = work / (codec + '.ready')
            hover = work / 'hover.ok'
            hover.unlink(missing_ok=True)
            ready.unlink(missing_ok=True)
            command = ['node', ROOT / 'tests/mac/browser.cjs', url, label, str(args.seconds), ready, hover]
            with subprocess.Popen(command) as browser:
                try:
                    deadline = time.monotonic() + 45
                    while browser.poll() is None and time.monotonic() < deadline:
                        if ready.exists():
                            status = subprocess.check_output([motion, '--state']).splitlines()[-1].split()
                            print('Mac output muted:', status[1] == b'1', flush=True)
                            if status[1] == b'1':
                                player = subprocess.Popen(['afplay', tone])
                                break
                        time.sleep(.2)
                    if browser.wait(args.seconds + 35) != 0:
                        raise RuntimeError(f'{label} browser playback failed')
                finally:
                    if browser.poll() is None:
                        browser.kill()
        finally:
            if player:
                player.terminate()
                player.wait()
            if host.poll() is None:
                stop(host)
