"""Short launch/resume evidence and the isolated runner's dependency handling."""
import json, pathlib, socket, tempfile, unittest
from unittest.mock import Mock, patch

from e2e_result import evaluate
from soak_result import churn_receiver, churn_video_failures, fresh_gap_ms


CAPTURE = ('capture backend opened backend="wgc"\n'
           'stream configured source_width=5120 source_height=1440 source_refresh_hz=240 source_pixel=Bgra8\n')
LOG = """RESULT frames=161 decoded_frames=161 audio_packets=425 failures=0
PICTURE_CONTENT frames_with_luma_contrast=161
AUDIO_SIGNAL samples=204000 peak=0.050099 rms=0.03
STEADY warmup_seconds=0.500 seconds=2.167 frames=131 fps=60.000 intervals_over_1_5_period=0
STEADY_HOST samples=131 mean_ms=0.000 p99_ms=0.000
ARRIVAL_INTERVAL samples=131 p99_ms=17.100 max_ms=17.300
VISUAL frames=131 unique=131 repeats=0 skipped_render_frames=0 unique_fps=60.000 coverage=1.000000
PERFORMANCE seconds=3.000 decoder_mean_ms=3.100
"""


class ChurnEvidence(unittest.TestCase):
    def setUp(self):
        self.measured = evaluate(LOG + 'INTEROPERABILITY PASS\n', 0, 'hevc', '1920x1080x60',
                                 host_log=CAPTURE, requested_capture='wgc',
                                 requested_source=dict(width=5120, height=1440, refresh_hz=240, pixel='Bgra8'))

    def test_short_receiver_requires_motion_but_omits_tone_continuity(self):
        result = churn_receiver(self.measured, LOG, 60, 3)
        self.assertTrue(result['passed'], result['failures'])
        self.assertIsNone(result['audio_continuous'])
        self.assertEqual(result['not_applicable'], ['audio_tone_blocks', 'audio_continuous'])
        # A three-second session cannot pass the full-length evaluator.
        self.assertFalse(self.measured['passed'])

    def test_churn_checks_preserve_decode_and_audio_limits_and_reject_frozen_or_truncated_video(self):
        boundary = self.measured | dict(steady_seconds=2, motion_coverage=.95, unique_fps=54, interval_max_ms=50)
        self.assertTrue(churn_receiver(boundary, LOG, 60, 3)['passed'])
        for change, reason in (
                (dict(comparison='fallback'), 'churn capture'),
                (dict(comparison='unmatched'), 'churn capture'),
                (dict(comparison='unverified'), 'churn capture'),
                (dict(client_exit=1), 'exited with code 1'),
                (dict(frames=30, decoded=30), 'more than 30'),
                (dict(decoded=160), 'decoded 160 of 161'),
                (dict(decode_failures=1), 'errors=1'),
                (dict(audio_packets=0), 'audible'),
                (dict(audio_peak=.001), 'audible'),
                (dict(steady_seconds=1.99), 'steady video'),
                (dict(motion_coverage=.949), 'coverage'),
                (dict(unique_fps=53.99), 'fresh FPS'),
                (dict(interval_max_ms=50.01), 'arrival gap'),
                (dict(unique_fps=None), 'missing churn measurements: unique_fps'),
                (dict(motion_coverage=float('nan')), 'missing churn measurements: motion_coverage')):
            with self.subTest(change=change):
                result = churn_receiver(boundary | change, LOG, 60, 3)
                self.assertFalse(result['passed'])
                self.assertIn(reason, ' '.join(result['failures']))

    def test_failure_reasons_only_include_known_measurements(self):
        log = LOG.replace('contrast=161', 'contrast=0') + 'TERMINATED error=-42\nprivate log detail\n'
        result = churn_receiver(self.measured | dict(client_exit=1), log, 60, 3)
        self.assertFalse(result['passed'])
        self.assertIn('luma contrast', ' '.join(result['failures']))
        self.assertIn('error -42', ' '.join(result['failures']))
        self.assertNotIn('private', json.dumps(result))
        clean = churn_receiver(self.measured, LOG + 'TERMINATED error=0\n', 60, 3)
        self.assertTrue(clean['passed'])

    def test_missing_barcode_does_not_refresh_a_stale_picture(self):
        rows = [dict(arrival_ms=i * 16, render_frame=sequence, picture_age_ms=10 if sequence else -1)
                for i, sequence in enumerate([1, 2, 0, 2, 2, 3, 4])]
        self.assertEqual(fresh_gap_ms(rows), 64)
        self.assertEqual(fresh_gap_ms(rows[:5]), 48)
        self.assertEqual(fresh_gap_ms(rows, 200), 104)

    def test_short_csv_must_cover_the_receiver_and_meet_freshness_limits(self):
        window = dict(frames=131, fresh_fps=54, picture_coverage=.95, fresh_gap_max_ms=50)
        self.assertEqual(churn_video_failures([window], self.measured, 60), [])
        for change in (dict(frames=130), dict(fresh_fps=53.99), dict(picture_coverage=.949),
                       dict(fresh_gap_max_ms=50.01), dict(fresh_gap_max_ms=None), dict(fresh_fps=float('nan'))):
            with self.subTest(change=change):
                self.assertTrue(churn_video_failures([window | change], self.measured, 60))


class ChurnRunner(unittest.TestCase):
    """Run main with local files, simulated processes, HTTP replies and a clock."""

    @classmethod
    def setUpClass(cls):
        try:
            import soak
        except ModuleNotFoundError as error:
            if error.name not in ('requests', 'urllib3'):
                raise
            raise unittest.SkipTest(f'requires {error.name}')
        cls.soak = soak

    def run_cases(self, names, *, failed=False, freeze=False, audio_tail=False, drain_error=False, hang=False,
                  receiver_hang=False, orphan=False, job_failure=None, binding_failure=None,
                  extra_idle=0, resume_delays=(), hide_first=False, stall_startup=False, resume_capture=CAPTURE):
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory).resolve()
            for name in ('butterpollo.exe', 'client.exe', 'gpu_load.exe', 'audio_probe.exe', 'motion_probe.exe',
                         'installed.log'):
                (root / name).touch()
            argv = ['soak.py', '--package', str(root), '--client', str(root / 'client.exe'),
                    '--gpu-load', str(root / 'gpu_load.exe'), '--work', str(root / 'work'), '--only', names]
            if 'fault-' in names:
                debug = root / 'debug/butterpollo.exe'
                debug.parent.mkdir()
                debug.write_bytes(b'debug')
                argv.extend(['--debug-host', str(debug)])
            now = 0
            delays = iter(resume_delays)

            def tick(seconds):
                nonlocal now
                now += seconds

            def prepare(args, run, port):
                (run / 'config/logs').mkdir(parents=True)
                (run / 'config/sunshine.conf').write_text(f'capture = wgc\nport = {port}\n')
                return {'PATH': ''}, dict(display_name='test', width=5120, height=1440,
                                          refresh_hz=240, hdr=False), dict(id='test', warning=None)

            url = 'rtsp://127.0.0.1:48744'
            pids = iter(range(42, 1000))
            rejected = []
            host_pid = ready_at = None

            def rows(udp):
                stage = 'release' if host_pid == 42 else 'debug'
                ports = [48732, 48733, 48734, 48736] if udp else [48718, 48723, 48724, 48725, 48744]
                if udp and (now < ready_at or binding_failure == (stage, 'missing')):
                    ports.remove(48736)
                if binding_failure == (stage, 'denied'):
                    raise PermissionError('denied')
                foreign = binding_failure == (stage, 'foreign') or (binding_failure == 'after-launch' and endpoints)
                return [(p, socket.htonl(0x7f000001), 999 if foreign and p == 48725 else host_pid) for p in ports]

            def spawn(command, *, cwd, stdout, **kwargs):
                nonlocal host_pid, ready_at
                folder = pathlib.Path(stdout.name).parent
                process = Mock(_handle=1, pid=next(pids), returncode=0, args=command)
                process.poll.return_value = None
                process.wait.return_value = 0
                if command[0].endswith('butterpollo.exe'):
                    host_pid, ready_at = process.pid, now + .2
                    process.terminate.side_effect = lambda: setattr(process.poll, 'return_value', 0)
                    with (cwd / 'config/logs/butterpollo.log').open('a') as log:
                        log.write('encoder capability probe completed\n')
                elif command[1].endswith('interop.py'):
                    api = self.soak.ownership
                    host = api.pairing_host(folder, kwargs['env'])
                    nested = Mock(pid=next(pids), args=[host.client_exe, url, *command[3:]], returncode=0)
                    nested.poll.return_value = nested.wait.return_value = 0
                    child = api.bind_receiver(folder, host, nested, nested.args)
                    api.finish_pairing(folder, child, nested)
                    process.poll.return_value = 0
                    (folder / 'pairing.json').write_text('{"uuid":"test","appid":1}')
                elif command[0].endswith('client.exe'):
                    if job_failure:
                        rejected.append((process, processes.Popen.call_count))
                        kernel.AssignProcessToJobObject.return_value = False
                        if job_failure == 'assign':
                            kernel.AssignProcessToJobObject.side_effect = OSError('assignment error')
                        if job_failure == 'kill':
                            process.kill.side_effect = OSError('kill error')
                        if job_failure == 'wait':
                            process.wait.side_effect = [OSError('wait error'), 0]
                        if job_failure == 'hang':
                            process.poll.return_value = process.wait.return_value = process.returncode = 3
                        return process
                    with (cwd / 'config/logs/butterpollo.log').open('a') as host_log:
                        host_log.write(resume_capture if folder.name == 'churn-02' else CAPTURE)
                    bad = failed and folder.name == 'churn-01'
                    process.wait.return_value = process.returncode = 3 if receiver_hang else int(bad)
                    if not hang:
                        process.poll.return_value = process.returncode
                    start = round(now * 1000)
                    if stall_startup and folder.name == 'churn-02':
                        start += 1400
                    end = start + 3000
                    first = start + (200 if audio_tail else 330)
                    arrivals = range(first + 505, end + 1, 5)
                    log = (LOG.replace('audio_packets=425', f'audio_packets={len(arrivals)}')
                           .replace('samples=204000', f'samples={len(arrivals) * 480}'))
                    stdout.write(log.replace('contrast=161', 'contrast=0') if bad else log)
                    stdout.write(f'AUDIO channels=2 samples=240\nRECEIVER_CLOCK start_ms={start} end_ms={end}\n')
                    if not hide_first or folder.name != 'churn-02':
                        stdout.write(f'FIRST_MOTION decoded_ms={first + 3} wire_frame=1 render_frame=1\n')
                    stdout.flush()
                    with (folder / 'audio.csv').open('w') as stream:
                        stream.write('arrival_ms,samples,min_rms,max_rms,min_channel_rms,max_channel_rms\n')
                        for at in arrivals:
                            stream.write(f'{at},240,-1,0,.03,.035\n')
                    with (folder / 'video.csv').open('w') as stream:
                        stream.write('wire_frame,arrival_ms,assembled_us,picture_age_ms,render_frame,frame_type,decode_ms\n')
                        for i in range(161):
                            picture = min(i + 1, 157) if freeze else i + 1
                            stream.write(f'{i+1},{first + i * 1000 / 60},{i * 1e6 / 60},10,{picture},2,3\n')
                    tick(end / 1000 - now)
                return process

            endpoints = []

            def session(endpoint_url, **kwargs):
                endpoint = endpoint_url.rsplit('/', 1)[-1]
                endpoints.append(endpoint)
                if endpoint == 'resume':
                    tick(next(delays, 0))
                return Mock(status_code=200, text=f'<root status_code="200"><sessionUrl0>{url}</sessionUrl0></root>')

            admin, client = Mock(), Mock()
            client.get.side_effect = session
            admin.get.return_value.json.return_value = {'sessions': []}
            if drain_error:
                admin.get.side_effect = [admin.get.return_value, TimeoutError('drain failed')]
            counters = dict(DedicatedUsage=0, SharedUsage=0, TotalCommitted=4096)
            state = dict(devices=[], processes=[], xinput_slots=[], working_set=1, handles=1, threads=1,
                         pid=42, gpu_memory_error=None, gpu_memory=[dict(target=0, process=counters, adapter=counters)])
            kernel = Mock()
            if orphan:
                def query(job, kind, accounting, *_):
                    accounting._obj.active = 1
                    return True
                kernel.QueryInformationJobObject.side_effect = query
            with (patch('sys.argv', argv), patch('soak.wait_idle'), patch('soak.installed_idle', lambda: tick(extra_idle)),
                  patch('soak.INSTALLED_LOG', root / 'installed.log'), patch('soak.socket.socket'),
                  patch('soak.prepare', side_effect=prepare), patch('soak.ownership.started', return_value=12345),
                  patch('soak.ownership.owner_rows', side_effect=rows),
                  patch('soak.ownership.is_pid_alive', return_value=True),
                  patch('soak.ownership.probe_process_started_unix_ms', return_value=12345),
                  patch('soak.create_job', return_value=(kernel, 1)), patch('soak.login_host') as login,
                  patch('soak.snapshot', return_value=state), patch('soak.subprocess') as processes,
                  patch('soak.requests.Session', side_effect=[admin, client]), patch('soak.time') as clock,
                  patch('soak.Guard') as guard, patch('builtins.print')):
                processes.Popen.side_effect = spawn
                guard.return_value.check.side_effect = lambda: 'encoder stalled' if hang and 'launch' in endpoints else None
                clock.monotonic.side_effect = lambda: now
                clock.perf_counter.side_effect = lambda: now
                clock.sleep.side_effect = tick
                code = self.soak.main()
            if job_failure:
                [(child, count)] = rejected
                self.assertEqual(processes.Popen.call_count, count)
                self.assertEqual(child.kill.call_count, int(job_failure != 'hang'))
                child.wait.assert_any_call(timeout=10)
            if binding_failure:
                debug = 'fault-' in names
                self.assertEqual(login.call_count, int(debug or binding_failure == 'after-launch'))
                self.assertEqual(processes.Popen.call_count, 6 if binding_failure == 'after-launch' else 5 if debug else 1)
                admin.post.assert_not_called()
                if binding_failure != 'after-launch':
                    admin.patch.assert_not_called()
                    self.assertLess(now, 92 if binding_failure[1] == 'missing' else 2)
            kernel.CloseHandle.assert_called_once_with(1)
            path = next((root / 'work').glob('*/result.json'))
            report = json.loads(path.read_text())
            self.assertEqual(code, self.soak.soak_status(report)[1])
            if hang or receiver_hang or job_failure == 'hang':
                self.assertEqual(code, 3)
            elif job_failure or binding_failure:
                self.assertEqual(code, 1)
                self.assertIn('OwnershipError', report['fatal'])
            else:
                self.assertNotIn('fatal', report)
            for case in report['results']:
                self.assertEqual(case, json.loads((path.parent / case['name'] / 'result.json').read_text()))
                if case['passed']:
                    folder = path.parent / case['name']
                    manifest = self.soak.ownership.load(folder / 'run-manifest.json')
                    self.assertEqual(manifest.host_pid, 42)
                    self.assertEqual(manifest.client_launch_args[0], url)
                    self.assertEqual(json.loads((folder / 'receiver-exit.json').read_text()),
                                     dict(pid=manifest.client_pid, started_unix_ms=12345, exit_code=0))
            return report, endpoints

    def test_all_pairs_can_pass_with_one_settled_snapshot_and_dispatch_per_resume(self):
        report, calls = self.run_cases(','.join(f'churn-{index:02}' for index in range(1, 53)))
        self.assertTrue(report['passed'])
        self.assertTrue(all(result['attempted'] for result in report['results']))
        self.assertEqual(calls, ['launch', 'resume', 'cancel'] * 26 + ['cancel'])
        self.assertEqual(sum('settled' in result for result in report['results']), 26)
        self.assertEqual(len(report['quick_reconnect']['seconds']), 26)
        self.assertTrue(all(row['receiver']['comparison'] == 'matched' for row in report['results']))

    def test_resume_needs_its_own_matching_backend_and_physical_source(self):
        for log in ('', CAPTURE.replace('5120', '1920'), CAPTURE.replace('240', '60'),
                    CAPTURE.replace('Bgra8', 'RgbaF16'), CAPTURE + CAPTURE.replace('wgc', 'ddx')):
            with self.subTest(log=log):
                report, _ = self.run_cases('churn-01,churn-02', resume_capture=log)
                launch, resume = report['results']
                self.assertTrue(launch['passed'])
                self.assertEqual(launch['receiver']['requested_source']['width'], 5120)
                self.assertFalse(resume['passed'])
                self.assertIn('churn capture', ' '.join(resume['failures']))
                self.assertFalse(report['passed'])

    def test_two_seconds_includes_dispatch_response_and_first_decoded_motion(self):
        for extra_idle, passed in [(1.267, True), (1.268, False)]:
            with self.subTest(extra_idle=extra_idle):
                report, _ = self.run_cases('churn-01,churn-02', extra_idle=extra_idle)
                self.assertEqual(report['quick_reconnect']['passed'], passed)

    def test_one_fast_resume_cannot_hide_a_slow_response_or_receiver_startup(self):
        for slow in (dict(resume_delays=(3, 0)), dict(stall_startup=True)):
            with self.subTest(slow=slow):
                report, _ = self.run_cases('churn-01,churn-02,churn-03,churn-04', **slow)
                self.assertFalse(report['passed'])
                self.assertFalse(report['quick_reconnect']['passed'])
                self.assertTrue(report['quick_reconnect']['first_picture_measured'])
                self.assertAlmostEqual(report['results'][1]['resume_dispatch_seconds'], .4)
                self.assertGreater(report['quick_reconnect']['seconds'][0], 2)
                self.assertAlmostEqual(report['quick_reconnect']['seconds'][1], .733)
                self.assertFalse(report['results'][1]['passed'])
                self.assertTrue(report['results'][3]['passed'])

    def test_missing_first_picture_is_never_substituted_with_request_time(self):
        report, _ = self.run_cases('churn-01,churn-02', hide_first=True)
        self.assertFalse(report['passed'])
        self.assertFalse(report['quick_reconnect']['passed'])
        self.assertFalse(report['quick_reconnect']['first_picture_measured'])
        self.assertIn('first decoded motion', report['results'][1]['failures'][0])
        self.assertNotIn('reconnect_seconds', report['results'][1])

    def test_failed_launch_blocks_only_its_resume_and_contributes_no_dispatch_time(self):
        report, calls = self.run_cases('churn-01,churn-02,churn-03,churn-04', failed=True)
        self.assertEqual(calls, ['launch', 'cancel', 'launch', 'resume', 'cancel', 'cancel'])
        launch, blocked, next_launch, resume = report['results']
        self.assertIn('luma contrast', ' '.join(launch['failures']))
        self.assertFalse(blocked['passed'])
        self.assertFalse(blocked['attempted'])
        self.assertIn('prerequisite churn-01 failed', blocked['failures'][0])
        self.assertNotIn('reconnect_seconds', blocked)
        self.assertTrue(next_launch['passed'] and resume['passed'])
        self.assertEqual(report['quick_reconnect']['seconds'], [resume['reconnect_seconds']])
        self.assertAlmostEqual(resume['reconnect_seconds'], .733)
        self.assertFalse(report['quick_reconnect']['passed'])
        self.assertIn('first decoded motion', report['quick_reconnect']['measurement'])
        self.assertFalse(report['quick_reconnect']['first_picture_measured'])

    def test_only_cannot_resume_a_different_launch(self):
        report, calls = self.run_cases('churn-01,churn-04')
        self.assertEqual(calls, ['launch', 'cancel', 'cancel'])
        self.assertIn('prerequisite churn-03 did not run', report['results'][1]['failures'][0])
        self.assertEqual(report['quick_reconnect']['seconds'], [])
        self.assertFalse(report['quick_reconnect']['passed'])

    def test_teardown_failure_cancels_the_reserved_launch(self):
        report, calls = self.run_cases('churn-01,churn-02', drain_error=True)
        self.assertEqual(calls, ['launch', 'cancel', 'cancel'])
        self.assertIn('teardown', report['results'][0]['failures'][0])
        self.assertFalse(report['results'][1]['attempted'])

    def test_short_freeze_at_the_end_fails_even_with_a_healthy_average(self):
        report, calls = self.run_cases('churn-01,churn-02', freeze=True)
        self.assertEqual(calls, ['launch', 'cancel', 'cancel'])
        launch, blocked = report['results']
        window = launch['video_windows'][0]
        self.assertGreater(window['fresh_fps'], 54)
        self.assertEqual(window['picture_coverage'], 1)
        self.assertIn('no fresh picture', launch['failures'][0])
        self.assertFalse(blocked['attempted'])

    def test_video_that_stops_while_audio_continues_fails(self):
        report, calls = self.run_cases('churn-01,churn-02', audio_tail=True)
        self.assertEqual(calls, ['launch', 'cancel', 'cancel'])
        launch, blocked = report['results']
        self.assertIn('no fresh picture for 133.3 ms', launch['failures'][0])
        self.assertFalse(blocked['attempted'])

    def test_hang_still_stops_the_run_before_any_dependent_or_later_case(self):
        report, calls = self.run_cases('churn-01,churn-02,churn-03', hang=True)
        self.assertEqual(calls, ['launch', 'cancel'])  # Final pairing cleanup only.
        self.assertEqual(report['gpu_hang'], 'encoder stalled')
        self.assertEqual(len(report['results']), 1)

    def test_job_failure_on_receiver_is_fatal_even_if_kill_or_wait_fails(self):
        for failure in ('refused', 'assign', 'kill', 'wait', 'hang'):
            with self.subTest(failure=failure):
                report, calls = self.run_cases('churn-01,churn-02,churn-03', job_failure=failure)
                self.assertEqual(calls, ['launch'])
                self.assertIn('job assignment failed', report['fatal'])
                if failure in ('kill', 'wait'):
                    self.assertIn(f'{failure} error', report['fatal'])
                self.assertFalse(report['passed'])

    def test_each_stage_requires_all_bindings_before_login(self):
        for stage, names in [('release', 'churn-01'), ('debug', 'fault-DXGI_ERROR_ACCESS_LOST')]:
            for failure, detail in [('missing', 'mic'), ('foreign', 'guest'), ('denied', 'denied')]:
                with self.subTest(stage=stage, failure=failure):
                    report, calls = self.run_cases(names, binding_failure=(stage, failure))
                    self.assertIn(detail, report['fatal'])
                    self.assertEqual(calls, [])

    def test_ownership_loss_during_launch_blocks_receiver_and_further_requests(self):
        report, calls = self.run_cases('churn-01,churn-02,churn-03', binding_failure='after-launch')
        self.assertIn('guest', report['fatal'])
        self.assertEqual(calls, ['launch'])

    def test_receiver_exit_three_stops_before_the_next_case_even_when_recording_fails(self):
        exited = self.soak.ownership.exited

        def fail_on_churn(folder, *args):
            if folder.name.startswith('churn-'):
                raise OSError('disk full')
            return exited(folder, *args)

        with patch('soak.ownership.exited', side_effect=fail_on_churn):
            report, calls = self.run_cases('churn-01,churn-02,churn-03', receiver_hang=True)
        self.assertEqual(calls, ['launch', 'cancel'])
        self.assertIn('code 3', report['gpu_hang'])
        self.assertIn('disk full', report['cleanup_error'])
        self.assertEqual(len(report['results']), 1)

    def test_orphan_prevents_a_pass_even_after_all_reconnects(self):
        report, _ = self.run_cases(','.join(f'churn-{index:02}' for index in range(1, 53)), orphan=True)
        self.assertTrue(report['quick_reconnect']['passed'])
        self.assertTrue(all(result['passed'] for result in report['results']))
        self.assertIn('remained', report['cleanup_error'])
        self.assertFalse(report['passed'])
        self.assertNotIn('limited', report)

    def test_session_errors_keep_status_but_drop_xml_and_urls(self):
        client = Mock()
        client.get.return_value = Mock(status_code=200, text='<root status_code="503" status_message="private"/>')
        with self.assertRaisesRegex(RuntimeError, r'^/resume failed \(status 503\)$'):
            self.soak.session_request(client, '', '/resume', timeout=1)
        client.get.side_effect = self.soak.requests.Timeout('private query')
        with self.assertRaisesRegex(RuntimeError, r'^/launch request failed \(Timeout\)$'):
            self.soak.session_request(client, '', '/launch', timeout=1)


if __name__ == '__main__':
    unittest.main()
