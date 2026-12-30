"""Release-sized checks for an isolated Mac host. Called by stream.py under its lock."""
import json
import os
import re
import subprocess
import time
from start import Client, owner, stop


def until(read, description, timeout=12):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if read():
            return
        time.sleep(.15)
    raise RuntimeError(f'timed out waiting for {description}')


def verify_clip(web, session, profile, codec, mode):
    response = session.post(web + '/api/dvr/clip', json={'duration_secs': 5}, timeout=10)
    if not response.ok:
        raise RuntimeError(f'clip save: {response.status_code} {response.text[:200]}')
    path = profile / 'clips' / (response.json()['clip']['id'] + '.mp4')
    tracks = subprocess.check_output(['ffprobe', '-v', 'error', '-show_streams', '-of', 'json', path])
    streams = json.loads(tracks)['streams']
    codecs = {s['codec_name'] for s in streams}
    assert any((s.get('width'), s.get('height')) == mode[:2] for s in streams), mode
    assert {codec, 'opus'} <= codecs, codecs
    # Preserve the video track's own time base. Rounding variable packet durations
    # to the average frame rate can manufacture duplicate timestamps on output.
    result = subprocess.run(['ffmpeg', '-xerror', '-v', 'error', '-i', path, '-enc_time_base:v', 'demux',
                             '-fps_mode', 'passthrough', '-f', 'null', '-'], check=True, timeout=10,
                            stderr=subprocess.PIPE)
    assert not result.stderr, result.stderr.decode(errors='replace')
    print(f'PASS replay decoded {codec} + opus', flush=True)


def exercise(args, work, launch_host, motion):
    """Restart even on a failed kill test, so the recovery journal gets its reader."""
    profile = work / 'config'
    before = subprocess.check_output([motion, '--state'])
    device = Client(work / 'paired', args.port)
    host = launch_host()
    try:
        web, session, enter = owner(args.port)
        device.pair(enter)
        app = device.apps()['Desktop']

        def run(name, url, mode, codec, *, kill=False, clip=False):
            nonlocal host
            w, h, fps = mode
            first = work / (name + '.yuv')
            env = dict(os.environ, BUTTERPOLLO_TEST_HOST='127.0.0.1', BUTTERPOLLO_TEST_PORT=str(args.port),
                       BUTTERPOLLO_TEST_FIRST_FRAME=str(first), BUTTERPOLLO_TEST_MIN_FPS=str(round(fps * args.min_fps_share)))
            command = [args.client, url, codec, str(w), str(h), str(fps), '8' if clip else '5', str(args.bitrate), '4']
            log = work / (name + '.log')
            with log.open('w') as out, subprocess.Popen(command, env=env, stdout=out, stderr=subprocess.STDOUT) as receiver:
                try:
                    until(lambda: first.exists() and first.stat().st_size > 0, name + ' first decoded picture')
                    if kill:
                        host.kill()
                        host.wait(10)
                        host = launch_host()
                        assert device.info().findtext('PairStatus') == '1'
                        print('PASS restarted after SIGKILL during playback', flush=True)
                        return
                    if clip:
                        time.sleep(4)
                        verify_clip(web, session, profile, codec, mode)
                    assert receiver.wait(18) == 0, log
                finally:
                    if receiver.poll() is None:
                        receiver.kill()
                    first.unlink(missing_ok=True)
            text = log.read_text()
            result = re.search(r'decoded_frames=(\d+) audio_packets=(\d+) failures=(\d+)', text)
            assert result and int(result[1]) > fps and int(result[2]) > 0 and result[3] == '0', log
            print(next(line for line in text.splitlines() if line.startswith('ARRIVAL_INTERVAL ')))
            print(f'PASS {name} {w}x{h} {codec} {result[0]}', flush=True)

        def restored():
            return not (profile / 'audio-recovery.json').exists() and subprocess.check_output([motion, '--state']) == before

        small, large = (1280, 720, 60), (1920, 1080, 60)
        run('start', device.launch(app, *small), small, 'h264', clip=True)
        assert device.info().findtext('currentgame') == app
        resumed = device._get('/resume', rikey=bytes(range(16)).hex(), rikeyid='123',
                              surroundAudioInfo='196610', corever='1').findtext('sessionUrl0')
        run('reconnect', resumed, small, 'h264')
        device.cancel()
        until(lambda: device.info().findtext('currentgame') == '0', 'quit')
        until(restored, 'virtual display and sound release before changing size')
        run('resize', device.launch(app, *large), large, 'hevc', clip=True)
        device.cancel()
        stop(host)
        until(restored, 'display and sound restoration after quit')
        host = launch_host()
        assert device.info().findtext('PairStatus') == '1'
        run('crash', device.launch(app, *small), small, 'h264', kill=True)
        until(restored, 'display and sound restoration after crash')
        run('recovered', device.launch(app, *large), large, 'hevc')
        device.cancel()
    finally:
        if host.poll() is None:
            stop(host)
    until(restored, 'display and sound restoration at exit')
    print('PASS display geometry, audio output and mute state restored')
