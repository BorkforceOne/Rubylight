"""Exercise check metrics without Git, network access or a build."""
import contextlib, io, json, pathlib, sys, tempfile, unittest
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import dev, dev_stats


class CheckStats(unittest.TestCase):
    def setUp(self):
        self.logs = pathlib.Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.enterContext(mock.patch.object(dev, 'default_log_root', return_value=self.logs))

    def write(self, name, **updates):
        path = self.logs / name / 'summary.json'
        path.parent.mkdir(parents=True)
        data = dict(status='passed', finished=True, elapsed_seconds=7.1, checks=[dict(wait='')])
        path.write_text(json.dumps(data | updates), encoding='utf-8')
        return path

    def stats(self):
        with contextlib.redirect_stdout(io.StringIO()) as out:
            self.assertEqual(dev.main(['stats', '--since', '2026-01-03', '--until', '2026-01-05', '--json']), 0)
        return json.loads(out.getvalue())

    def test_selects_utc_days_and_counts_waits_per_stage_but_runs_once(self):
        self.write('a/20260102T235959')
        self.write('a/20260103T000000', status='stale', checks=[dict(wait='6 s'), dict(wait='4 s')])
        self.write('b/20260104T235959', status='partial')
        self.write('b/20260105T000000')
        self.write('b/20260104T130000', status='incomplete', finished=False, checks=[dict(wait='50 s')])
        report = self.stats()
        self.assertEqual(report['statuses'], dict(stale=1, partial=1, incomplete=1))
        self.assertEqual(report['finished'], 2)
        self.assertEqual(report['stale_finished'], 1)
        self.assertEqual(report['elapsed_seconds'], 14.2)
        self.assertEqual(report['stale_seconds'], 7.1)
        self.assertEqual(report['runs_with_wait'], 1)
        self.assertEqual(report['stage_wait_seconds'], 10)
        self.assertEqual(report['longest_wait_seconds'], 6)

    def test_corrupt_and_old_runs_are_explicitly_excluded(self):
        self.write('a/20260103T000000').write_text('{}')
        self.write('a/20260103T000001').write_text('{')
        self.write('a/20260103T000002', checks=[dict(wait='bad')])
        self.write('a/20260103T000003', status='stale', finished=False)
        report = self.stats()
        self.assertEqual(report['excluded'], 3)
        self.assertEqual(report['statuses'], dict(stale=1))
        self.assertEqual(report['finished'], 0)
        self.assertEqual(report['stale_finished'], 0)

    def test_build_metrics_only_include_passing_stages_in_finished_passed_or_partial_runs(self):
        host = dict(name='host', kind='host', result='PASS', time='42 s', wait='30 s', metrics=dict(
            cargo_build_seconds=19.75, cargo_compilations=5, cargo_recompilations=2, slot_affinity=0,
            sccache_machine_rust_hits=10, sccache_machine_rust_misses=30, sccache_machine_rust_errors=1))
        app = dict(name='app', kind='gradle', result='PASS', time='5 s', wait='', metrics=dict(
            gradle_executed=1, gradle_from_cache=3, gradle_up_to_date=6, slot_affinity=1,
            sccache_machine_rust_hits=10, sccache_machine_rust_misses=0, sccache_machine_rust_errors=0))
        self.write('a/20260103T000000', status='partial', checks=[host, app, dict(host, result='SKIP')])
        self.write('a/20260104T000000', status='stale', checks=[host])
        self.write('a/20260104T000001', status='failed', checks=[app])
        self.write('a/20260104T000002', finished=False, checks=[app])
        self.write('a/20260105T000000', checks=[host])
        report = self.stats()['build_health']
        self.assertEqual(report['stages']['host'], dict(samples=1, median_seconds=42, total_seconds=42))
        self.assertEqual(report['slot_affinity'], dict(observations=2, same_owner=1, same_owner_pct=50))
        self.assertEqual(report['cargo'], dict(timed_stages=1, build_seconds=19.75, counted_stages=1,
                                               compilations=5, recompilations=2))
        self.assertEqual(report['gradle'], dict(stages=1, executed=1, from_cache=3, up_to_date=6, reuse_pct=90))
        self.assertEqual(report['sccache_machine_rust'], dict(windows=2, windows_with_errors=1, active_windows=2,
                                                              median_hit_pct=62.5))

    def test_missing_and_invalid_metrics_are_unknown(self):
        check = dict(name='host', kind='host', result='PASS', time='1 s', wait='')
        self.write('a/20260103T000000', checks=[check, dict(check, metrics='bad'), dict(check, metrics=dict(
            slot_affinity=True, cargo_build_seconds=float('nan'), cargo_compilations=1, cargo_recompilations=5,
            gradle_executed=-1, gradle_from_cache=0, gradle_up_to_date=1, sccache_machine_rust_hits=1))])
        report = self.stats()['build_health']
        self.assertEqual(report['stages']['host']['samples'], 3)
        for key in ('slot_affinity', 'cargo', 'gradle', 'sccache_machine_rust'):
            self.assertEqual(report[key], {})

    def test_idle_cache_has_no_hit_rate_and_warm_build_has_zero_compiles(self):
        metrics = dict(cargo_compilations=0, cargo_recompilations=0, sccache_machine_rust_hits=0,
                       sccache_machine_rust_misses=0, sccache_machine_rust_errors=0)
        check = dict(name='host', kind='host', result='PASS', time='0 s', wait='', metrics=metrics)
        self.write('a/20260103T000000', checks=[check])
        report = self.stats()['build_health']
        self.assertEqual(report['sccache_machine_rust'], dict(windows=1, windows_with_errors=0))
        self.assertEqual(report['cargo'], dict(counted_stages=1, compilations=0, recompilations=0))

    def history(self, seconds, executed=2, tasks=20):
        rows = []
        for i, duration in enumerate(seconds):
            metrics = dict(gradle_executed=executed if i >= 5 else 2, gradle_up_to_date=tasks,
                           gradle_from_cache=0, cargo_build_seconds=duration - 5)
            check = dict(name='app', kind='gradle', result='PASS', time=f'{duration} s',
                         coverage='test', items=['Example'], metrics=metrics)
            rows.append(dict(started_at=f'2026-01-{i+1:02d}T00:00:00+00:00', status='passed', finished=True,
                             platform='linux', scope=dict(local=True, fast=False), checks=[check]))
        return rows

    def test_alerts_compare_nonoverlapping_medians_in_timestamp_order(self):
        rows = self.history([30] * 5 + [45, 50, 20], executed=20)
        report = dev_stats.build_health(reversed(rows))
        self.assertEqual(report['comparisons'], 3)
        self.assertEqual(len(report['alerts']), 3)
        self.assertIn('stage median 30s to 45s', report['alerts'][0])
        self.assertIn('Cargo median 25s to 40s', report['alerts'][1])
        self.assertIn('Gradle reuse median', report['alerts'][2])

    def test_repeated_compilation_needs_absolute_and_relative_increase(self):
        for old, new, expected in ((2, 6, 0), (12, 17, 0), (10, 15, 1)):
            with self.subTest(old=old, new=new):
                rows = self.history([30] * 8)
                for i, row in enumerate(rows):
                    row['checks'][0].update(name='host', kind='host', metrics=dict(
                        cargo_compilations=40, cargo_recompilations=old if i < 5 else new))
                alerts = dev_stats.build_health(rows)['alerts']
                self.assertEqual(len(alerts), expected)
                if expected:
                    self.assertIn('recompilations median 10 to 15', alerts[0])

    def test_incremental_shared_and_unknown_modes_are_separate(self):
        rows = self.history([30] * 5 + [50] * 3)
        for record in rows[:5]:
            record['scope']['incremental'] = False
        for mode in (None, True):
            if mode is not None:
                for record in rows[5:]:
                    record['scope']['incremental'] = mode
            self.assertEqual(dev_stats.build_health(rows)['comparisons'], 0)

    def test_insufficient_or_mismatched_history_never_triggers(self):
        rows = self.history([30] * 5 + [50] * 3, executed=20)
        self.assertEqual(dev_stats.build_health(rows[1:])['comparisons'], 0)
        rows[0]['checks'][0]['items'] = ['Other']
        self.assertEqual(dev_stats.build_health(rows)['comparisons'], 0)
        rows = self.history([30] * 5 + [31, 32, 500], executed=6, tasks=3)
        self.assertEqual(dev_stats.build_health(rows)['alerts'], [])
        rows[-1]['checks'][0].pop('metrics')
        self.assertEqual(dev_stats.build_health(rows)['comparisons'], 1)


if __name__ == '__main__':
    unittest.main()
