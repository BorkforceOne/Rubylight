"""Read-only Actions timing fixtures, including partial reruns."""
import contextlib, io, json, pathlib, sys, tempfile, unittest
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import build_times as bt  # noqa: E402


def at(seconds):
    return f'2026-12-25T10:00:{seconds:02}Z'


def job(name, start, end, *, created=1, attempt=1, conclusion='success', runner=7, steps=()):
    return dict(name=name, run_attempt=attempt, conclusion=conclusion, runner_id=runner,
                created_at=at(created), started_at=at(start), completed_at=at(end), steps=steps)


def run(attempt=1):
    return dict(id=42, head_sha='a' * 40, created_at=at(0), run_attempt=attempt,
                status='completed', conclusion='success')


class BuildTimes(unittest.TestCase):
    def test_batch_overlapping_runs_gaps_and_approval(self):
        a = bt.summarize('Rubylight', run(), [job('test', 3, 21), job('lint', 5, 10)])
        b = bt.summarize('nightjar', dict(run(), created_at=at(8)),
                         [job('package', 12, 31, created=10), job('sign', 35, 40, created=31)])
        result = bt.batch([b, a], '2026-12-25T09:59:55Z', at(45), '2026-12-25T11:00:52+01:00')
        self.assertEqual(result['elapsed_seconds'], 45)
        self.assertEqual(result['first_start_delay_seconds'], 3)
        self.assertEqual(result['active_seconds'], 33)
        self.assertEqual(result['to_ready_seconds'], 50)
        self.assertEqual(result['approval_seconds'], 7)
        for args in [(at(2),), (at(0), at(20)), (None, None, at(52)), (None, at(50), at(49))]:
            with self.assertRaises(ValueError):
                bt.batch([a], *args)

    def test_carry_over_and_cancelled_before_runner(self):
        gate = job('gate', 2, 6)
        jobs = [dict(gate, run_attempt=2, created_at=at(30)), gate,
                job('simulator', 6, 25, created=6, conclusion='cancelled', runner=0),
                job('simulator', 41, 52, created=30, attempt=2),
                job('skipped', 54, 53, conclusion='skipped')]
        report = bt.batch([bt.summarize('Rubylight', run(2), jobs)])
        result, = report['runs']
        self.assertEqual(result['retries'], 1)
        self.assertEqual(result['retry_seconds'], 27)
        self.assertEqual(report['elapsed_seconds'], 52)
        self.assertEqual(report['active_seconds'], 15)
        self.assertIsNone(report['approval_seconds'])
        _, cancelled, retried = result['jobs']
        self.assertIsNone(cancelled['start_delay_seconds'])
        self.assertEqual(cancelled['cancelled_wait_seconds'], 19)
        self.assertEqual(retried['start_delay_seconds'], 11)

    def test_batch_uses_instants_across_time_zones(self):
        a = bt.summarize('Rubylight', run(), [job('test', 3, 21)])
        early = dict(job('test', 2, 6), completed_at='2026-12-25T11:00:06+01:00')
        b = bt.summarize('nightjar', dict(run(), created_at='2026-12-25T09:00:01-01:00'),
                         [early, job('package', 12, 19)])
        result = bt.batch([b, a])
        self.assertEqual(result['start_at'], at(0))
        self.assertEqual(result['last_job_at'], at(21))
        self.assertEqual(b[0]['last_job_at'], at(19))

    def test_missing_or_unfinished_attempt_is_unavailable(self):
        for metadata in [run(2), dict(run(), status='in_progress')]:
            with self.assertRaises(ValueError):
                bt.summarize('Rubylight', metadata, [job('test', 2, 4)])

    def test_retry_cannot_start_before_the_previous_attempt_finished(self):
        first = [job('lint', 1, 5), job('test', 20, 25, conclusion='failure')]
        for early in [job('test', 2, 3, attempt=2), job('test', 24, 28, attempt=2)]:
            with self.assertRaisesRegex(ValueError, 'attempt'):
                bt.summarize('Rubylight', run(2), [*first, early])

    def test_partial_step_and_missing_queue_timestamp_are_not_zero(self):
        test = dict(job('test', 2, 10), created_at=None, steps=[dict(job('Test Rust', 3, 10), completed_at=None)])
        result, _ = bt.summarize('Rubylight', run(), [test])
        row, = result['jobs']
        self.assertIsNone(row['start_delay_seconds'])
        self.assertIsNone(row['phases_seconds']['Test Rust'])

    def test_fetch_all_pages_and_attempts_without_logs(self):
        test = job('test', 2, 19, steps=[job('Test Rust', 3, 16)])
        package = 'Run ./.github/actions/windows-package'
        sign = job('sign-windows', 21, 32, steps=[job('Log in to SimplySign', 21, 23), job('Sign', 23, 30),
                                                 job('Unsigned', 30, 30, conclusion='skipped')])
        pages = [dict(total_count=3, jobs=[test, job('windows', 3, 20, steps=[job(package, 4, 17)])]),
                 dict(total_count=3, jobs=[sign])]
        output = io.StringIO()
        with mock.patch('subprocess.check_output', side_effect=map(json.dumps, [run(), pages])) as gh:
            with contextlib.redirect_stdout(output):
                self.assertEqual(bt.main(['nightjar:42', '--json']), 0)
        base = 'repos/RamazanKara/nightjar/actions/runs/42'
        pages_command = ['gh', 'api', base + '/jobs?filter=all&per_page=100', '--paginate', '--slurp']
        self.assertEqual([call.args[0] for call in gh.call_args_list], [['gh', 'api', base], pages_command])
        jobs = json.loads(output.getvalue())['runs'][0]['jobs']
        self.assertEqual([j['phases_seconds'] for j in jobs],
                         [{'Test Rust': 13}, {package: 13}, {'Log in to SimplySign': 2, 'Sign': 7}])

    def test_incomplete_pages_and_bad_id_are_rejected(self):
        output = io.StringIO()
        responses = map(json.dumps, [run(), [dict(total_count=1, jobs=[])]])
        with mock.patch('subprocess.check_output', side_effect=responses):
            with contextlib.redirect_stdout(output):
                self.assertEqual(bt.main(['42', '--json']), 1)
                self.assertIn('unavailable', json.loads(output.getvalue()))
            with self.assertRaises(ValueError):
                bt.fetch('nightjar:42/logs')

    def test_multiple_runs_preserve_input_order_without_duplicate_requests(self):
        def fake_fetch(spec):
            return bt.summarize('Rubylight', dict(run(), id=int(spec)), [job('test', 3, 5)])

        output = io.StringIO()
        with mock.patch.object(bt, 'fetch', side_effect=fake_fetch) as fetch, contextlib.redirect_stdout(output):
            self.assertEqual(bt.main(['42', '21', '42', '--json']), 0)
        self.assertEqual(fetch.call_count, 2)
        self.assertEqual([row['id'] for row in json.loads(output.getvalue())['runs']], [42, 21])

    def test_local_samples_are_separate_and_never_echo_log_text(self):
        with tempfile.TemporaryDirectory() as folder:
            path = pathlib.Path(folder) / 'test.log'
            path.write_text('private text\n2026-12-25T10:00:00.123Z   '
                            'Finished `test` profile [unoptimized] target(s) in 2m 7s\n'
                            '\x1b[32m Summary\x1b[0m [  17.124s] 123 tests run\n'
                            '    Finished `test` profile [unoptimized] target(s) in 0.30s\n', encoding='utf-8')
            self.assertEqual(bt.local_times(path), dict(cargo_build_including_link_seconds=[127, 0.3],
                                                        nextest_seconds=[17.124], lld_link_seconds=None))
            path.write_text('  Input File Reading:               1 ms ( 50.9%)\n'
                            'Total Linking Time:                 3 ms (100.0%)\n'
                            'Total Linking Time:                12 ms\n', encoding='utf-8')
            self.assertEqual(bt.local_times(path)['lld_link_seconds'], [0.003])
            path.write_text('private text', encoding='utf-8')
            output = io.StringIO()
            with contextlib.redirect_stdout(output):
                self.assertEqual(bt.main(['--log', str(path)]), 0)
            self.assertIn('unavailable', output.getvalue())
            self.assertNotIn('private', output.getvalue())


class Comparison(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.paths = []
        for day, seconds in enumerate([38, 40, 40, 42, 59, 29, 30, 30, 30, 31], 1):
            # Overlapping jobs, including a failed attempt and its replacement.
            host = bt.summarize('Rubylight', dict(run(2), id=day),
                                [job('test', 2, 6, conclusion='failure'), job('test', 17, 26, attempt=2)])
            client = bt.summarize('nightjar', dict(run(), id=day + 10), [job('package', 3, 25)])
            approval = at(55) if day % 2 == 0 else None
            data = bt.batch([host, client], at(0), at(seconds), approval)
            path = pathlib.Path(directory.name) / f'{day}.json'
            path.write_text(json.dumps(data).replace('2026-12-25', f'2026-12-{day:02}'), encoding='utf-8')
            self.paths.append(str(path))
        self.args = ['--before', *self.paths[:5], '--after', *reversed(self.paths[5:])]

    def invoke(self, args, expected=0):
        output = io.StringIO()
        with mock.patch.object(bt, 'fetch', side_effect=AssertionError), contextlib.redirect_stdout(output):
            self.assertEqual(bt.main(args), expected, output.getvalue())
        return output.getvalue()

    def test_compare_saved_batches_by_wall_time_without_approval_or_double_counting_retries(self):
        report = json.loads(self.invoke(self.args + ['--json']))
        self.assertEqual(report['before'], dict(batches=5, median_to_ready_seconds=40,
                                               approvals=2, median_approval_seconds=14))
        self.assertEqual(report['after'], dict(batches=5, median_to_ready_seconds=30,
                                              approvals=3, median_approval_seconds=25))
        self.assertEqual(report['reduction_percent'], 25)
        self.assertTrue(report['timing_target_met'])
        self.assertIn('coverage', report['limits'])
        self.assertIn('25%', self.invoke(self.args))

    def test_offsets_are_compared_as_instants_and_missing_approvals_remain_unknown(self):
        for path in self.paths:
            p = pathlib.Path(path)
            data = json.loads(p.read_text(encoding='utf-8'))
            data.update(approved_at=None, approval_seconds=None)
            data['start_at'] = data['start_at'].replace('10:00:00Z', '11:00:00+01:00')
            p.write_text(json.dumps(data), encoding='utf-8')
        report = json.loads(self.invoke(self.args + ['--json']))
        self.assertIsNone(report['before']['median_approval_seconds'])
        self.assertEqual(report['before']['approvals'], 0)

    def test_a_slowdown_is_a_negative_reduction(self):
        for path in self.paths[5:]:
            p = pathlib.Path(path)
            data = json.loads(p.read_text(encoding='utf-8'))
            data.update(ready_at=data['start_at'][:-3] + '44Z', to_ready_seconds=44,
                        approval_seconds=11 if data['approved_at'] else None)
            p.write_text(json.dumps(data), encoding='utf-8')
        report = json.loads(self.invoke(self.args + ['--json']))
        self.assertEqual(report['reduction_percent'], -10)
        self.assertFalse(report['timing_target_met'])

    def test_reject_incomplete_duplicated_or_overlapping_samples(self):
        for args in [self.args[:-1], self.args[:6], self.args + [self.paths[0]],
                     ['--before', self.paths[0], *self.args],
                     ['--before', *self.paths[5:], '--after', *self.paths[:5]]]:
            self.assertIn('unavailable', json.loads(self.invoke(args + ['--json'], 1)))
        p = pathlib.Path(self.paths[-1])
        original = p.read_text(encoding='utf-8')
        for invalid in [original.replace('2026-12-10', '2026-12-09'), original.replace('10:00:00Z', '10:00:00'),
                        original.replace('10:00:00Z', '10:00:00+01:70'), original.replace('"id": 10', '"id": 1'),
                        original.replace('"started_at": "2026-12-10T10:00:02Z"', '"started_at": null'),
                        original.replace('"retries": 1', '"retries": 2'), '[]', '{}', 'invalid']:
            p.write_text(invalid, encoding='utf-8')
            self.assertIn('unavailable', json.loads(self.invoke(self.args + ['--json'], 1)))
        data = json.loads(original)
        # A saved job can have a plausible duration but start before the previous attempt ended.
        bad = json.loads(original)
        bad['runs'][0]['jobs'][1].update(started_at='2026-12-10T10:00:05Z', execution_seconds=21)
        p.write_text(json.dumps(bad), encoding='utf-8')
        self.assertIn('unavailable', json.loads(self.invoke(self.args + ['--json'], 1)))
        for changes in [dict(start_source='first run created'), dict(ready_at=None), dict(runs=data['runs'][:1]),
                        dict(runs=[data['runs'][0], dict(data['runs'][1], conclusion='failure')]),
                        dict(ready_at='2026-12-10T10:00:24Z', to_ready_seconds=24, approval_seconds=31),
                        dict(to_ready_seconds=29), dict(approval_seconds=9), dict(start_at=123)]:
            with self.subTest(changes=changes):
                p.write_text(json.dumps(dict(data, **changes)), encoding='utf-8')
                self.assertIn('unavailable', json.loads(self.invoke(self.args + ['--json'], 1)))


if __name__ == '__main__':
    unittest.main()
