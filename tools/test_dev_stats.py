"""Exercise check metrics without Git, network access or a build."""
import contextlib, io, json, pathlib, sys, tempfile, unittest
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import dev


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


if __name__ == '__main__':
    unittest.main()
