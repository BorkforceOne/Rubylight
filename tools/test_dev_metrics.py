"""Optional per-stage measurements without a compiler, daemon, or shared build pool."""
import contextlib, io, json, pathlib, subprocess, sys, tempfile, unittest
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import dev
import dev_handoff
import dev_metrics


def stats(requests, hits, misses=0, errors=0):
    return json.dumps(dict(stats=dict(
        compile_requests=requests,
        cache_hits=dict(counts={'Rust': hits, 'C/C++': 3}),
        cache_misses=dict(counts={'Rust': misses}),
        cache_errors=dict(counts={'Rust': errors} if errors else {}))))


class BuildMetrics(unittest.TestCase):
    def setUp(self):
        self.base = pathlib.Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.log = self.base / 'check.log'

    def test_build_time_excludes_tests_and_repetitions_match_name_and_version(self):
        self.log.write_text(
            '   Compiling one v0.2.1 (local)\n   Compiling one v0.3.0\n'
            '    Finished `dev` profile [unoptimized] target(s) in 1m 12s\n'
            '   \x1b[32mCompiling\x1b[0m one v0.2.1 (local)\n'
            '    Finished `test` profile [unoptimized] target(s) in 0.41s\n'
            '    Summary [102.3s]\n== took 103 s: cargo nextest run\n', encoding='utf-8')
        self.assertEqual(dev_metrics.log_metrics(self.log),
                         dict(cargo_build_seconds=72.41, cargo_compilations=3, cargo_recompilations=1))

    def test_missing_and_incomplete_logs_do_not_fabricate_measurements(self):
        self.assertEqual(dev_metrics.log_metrics(self.log), {})
        self.log.write_text('== took 4 s: cargo fmt\n4 actionable tasks: 2 executed\n'
                            '1 actionable task: 1 unknown\n', encoding='utf-8')
        self.assertEqual(dev_metrics.log_metrics(self.log), {})
        self.log.write_text('4 actionable tasks: 1 executed, 2 from cache, 1 up-to-date\n'
                            '1 actionable task: 1 up-to-date\n', encoding='utf-8')
        self.assertEqual(dev_metrics.log_metrics(self.log),
                         dict(gradle_executed=1, gradle_from_cache=2, gradle_up_to_date=2))

    def test_cache_unavailable_reset_or_invalid_is_never_zero(self):
        for bad in (FileNotFoundError(), subprocess.TimeoutExpired('sccache', 1), '{}', 'bad json',
                    stats(0, 0), stats(9, -1), stats(9, True), stats(9, 3), stats(7, 5)):
            with self.subTest(bad=bad), mock.patch.object(subprocess, 'check_output',
                                                          side_effect=[stats(8, 4), bad]):
                cache = dev_metrics.CacheWindow()
                cache.start({'RUSTC_WRAPPER': 'sccache'})
                self.assertEqual(cache.delta(), {})
        with mock.patch.object(subprocess, 'check_output') as probe:
            cache = dev_metrics.CacheWindow()
            cache.start({'RUSTC_WRAPPER': 'other'})
            self.assertEqual(cache.delta(), {})
            probe.assert_not_called()

    def test_slot_affinity_uses_previous_owner(self):
        lock = self.base / '0.lock'
        with mock.patch.object(dev, 'claim_target'), mock.patch.object(dev.build_lock, 'prune_pool'):
            for owner, expected in ((None, {}), (self.base, {'slot_affinity': 1}),
                                    (self.base / 'other', {'slot_affinity': 0})):
                if owner:
                    lock.with_suffix('.owner').write_text(str(owner), encoding='utf-8')
                metrics = {}
                dev.claim_slot(lock, self.base, metrics=metrics)
                self.assertEqual(metrics, expected)

    def test_summary_captures_machine_window_without_changing_failure_or_skip(self):
        checks = [dev.Check('host', 'host'), dev.Check('app', 'gradle', skip='elsewhere')]
        env = {'RUSTC_WRAPPER': 'sccache.exe'}

        def fail(command, log, *args, **kwargs):
            log.write_text('   Compiling example v1.2.3\n', encoding='utf-8')
            return 1

        with mock.patch.object(dev, 'plan', return_value=(checks, [])), \
                mock.patch.object(dev, 'host_env', return_value=env), mock.patch.object(dev, 'run', side_effect=fail), \
                mock.patch.object(dev.build_lock, 'end_children_with_me'), \
                mock.patch.object(dev_handoff, 'snapshot', return_value=('head', 'clean')), \
                mock.patch.object(dev_handoff, 'current', return_value=True), \
                mock.patch.object(subprocess, 'check_output', side_effect=[stats(5, 1), stats(12, 4, 2, 1)]) as probe, \
                contextlib.redirect_stdout(io.StringIO()):
            code = dev.main(['check', '--fast', '--paths', 'tools/dev.py', '--log-dir', str(self.base),
                             '--lock-directory', str(self.base / 'locks'), '--pool', str(self.base / 'pool')])
        self.assertEqual(code, 1)
        path, = self.base.glob('*/summary.json')
        host, app = json.loads(path.read_text(encoding='utf-8'))['checks']
        self.assertEqual((host['result'], app['result']), ('FAIL', 'SKIP'))
        self.assertNotIn('metrics', app)
        self.assertEqual(host['metrics'], dict(cargo_compilations=1, cargo_recompilations=0,
                                              sccache_machine_rust_hits=3, sccache_machine_rust_misses=2,
                                              sccache_machine_rust_errors=1))
        self.assertEqual(probe.call_count, 2)
        for call in probe.call_args_list:
            self.assertEqual(call.args[0], ['sccache.exe', '--show-stats', '--stats-format=json'])
            self.assertLessEqual(call.kwargs['timeout'], 1)


if __name__ == '__main__':
    unittest.main()
