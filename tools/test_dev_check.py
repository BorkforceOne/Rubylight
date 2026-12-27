"""Check execution against a moving Git checkout, without running any builds."""
import contextlib, io, json, pathlib, sys, tempfile, unittest
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import dev
import dev_handoff


class CheckExecution(unittest.TestCase):
    def setUp(self):
        base = pathlib.Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.logs = base / 'logs'
        self.root = base / 'checkout'
        self.root.mkdir()
        self.file = self.root / 'file.py'
        self.file.write_bytes(b'old')
        dev.git('init', '-q', root=self.root)
        dev.git('add', '.', root=self.root)
        dev.git('-c', 'user.name=Test', '-c', 'user.email=test@example.invalid',
                '-c', 'commit.gpgSign=false', 'commit', '-qm', 'fixture', root=self.root)
        self.head = dev.git('rev-parse', 'HEAD', root=self.root).strip()
        self.enterContext(mock.patch.object(dev, 'ROOT', self.root))
        self.enterContext(mock.patch.object(dev.build_lock, 'end_children_with_me'))
        self.plan = self.enterContext(mock.patch.object(dev, 'plan', return_value=([dev.Check('tools', 'tools')], [])))
        self.execute = self.enterContext(mock.patch.object(dev, 'execute', return_value=True))
        self.enterContext(contextlib.redirect_stdout(io.StringIO()))
        self.enterContext(contextlib.redirect_stderr(io.StringIO()))

    def check(self, *args):
        return dev.main(['check', '--log-dir', str(self.logs), '--base', 'HEAD', *args])

    def summary(self):
        path, = self.logs.glob('*/summary.json')
        return json.loads(path.read_text(encoding='utf-8'))

    def test_lane_timeout_counts_actual_wait_without_execution_time(self):
        self.plan.return_value = ([dev.Check('web', 'web')], [])
        clock = mock.Mock()
        clock.monotonic.return_value = 10
        clock.sleep.side_effect = lambda _: setattr(clock.monotonic, 'return_value', 16)
        with mock.patch.object(dev, 'time', clock), mock.patch.object(dev.build_lock, 'time', clock), \
                mock.patch.object(dev.build_lock, 'web_lanes', return_value=[]):
            self.assertEqual(self.check('--lock-timeout', '4', '--lock-directory', str(self.logs / 'locks')), 1)
        self.execute.assert_not_called()
        row, = self.summary()['checks']
        self.assertEqual((row['result'], row['wait'], row['time']), ('FAIL', '6 s', '0 s'))
        self.assertIn('still waiting', pathlib.Path(row['detail']).read_text(encoding='utf-8'))

    def test_waiting_cargo_rechecks_before_claim_and_blocks_the_queue_even_if_restored(self):
        self.plan.return_value = ([dev.Check('host', 'host'), dev.Check('service', 'service')], [])
        self.file.write_bytes(b'dirty')

        @contextlib.contextmanager
        def wait(*args, **kwargs):
            self.file.write_bytes(b'other')
            try:
                yield mock.Mock(waited=3, taken={})
            finally:
                self.file.write_bytes(b'dirty')

        with mock.patch.object(dev.build_lock, 'cargo_slots', return_value=1), \
                mock.patch.object(dev, 'StageLease', side_effect=wait) as lease, \
                mock.patch.object(dev, 'stage_target') as target:
            self.assertEqual(self.check('--keep-going'), 1)
        lease.assert_called_once()
        target.assert_not_called()
        self.execute.assert_not_called()
        data = self.summary()
        self.assertEqual(data['status'], 'stale')
        self.assertFalse(data['passed'])
        self.assertTrue(data['finished'])
        self.assertEqual(data['remaining'], ['host', 'service'])
        self.assertEqual([row['result'] for row in data['checks']], ['NOT RUN', 'NOT RUN'])
        self.assertEqual([row['wait'] for row in data['checks']], ['3 s', ''])
        self.assertTrue(all('changed' in row['detail'] for row in data['checks']))

    def test_dirty_local_checks_share_revalidation_across_lightweight_stages(self):
        self.file.write_bytes(b'dirty')
        self.plan.return_value = ([dev.Check(kind, kind) for kind in ('arch', 'i18n', 'generated', 'tools')], [])
        with mock.patch.object(dev_handoff, 'current', wraps=dev_handoff.current) as current:
            self.assertEqual(self.check('--local'), 0)
        self.assertEqual(current.call_count, 2)  # once after planning, once at completion
        self.assertEqual(self.execute.call_count, 4)
        self.assertEqual(self.summary()['status'], 'passed')

    def test_next_python_suite_stops_if_the_base_disappears(self):
        dev.git('branch', 'base', root=self.root)
        self.plan.return_value = ([dev.Check('tools', 'tools'), dev.Check('release', 'python')], [])

        def drop_base(*args, **kwargs):
            dev.git('branch', '-d', 'base', root=self.root)
            return True

        self.execute.side_effect = drop_base
        self.assertEqual(self.check('--base', 'base'), 1)
        self.execute.assert_called_once()
        data = self.summary()
        self.assertEqual(data['status'], 'stale')
        self.assertEqual([row['result'] for row in data['checks']], ['PASS', 'NOT RUN'])

    def test_expect_head_requires_check_and_a_full_commit_sha(self):
        for args in (['check', '--expect-head', self.head[:7]], ['test-suite', 'tools', '--expect-head', self.head]):
            with self.assertRaises(SystemExit) as error:
                dev.main(args)
            self.assertEqual(error.exception.code, 2)

    def test_wrong_head_or_untracked_file_outside_selection_rejected_before_planning(self):
        self.assertEqual(self.check('--expect-head', 'f' * 40), 1)
        (self.root / 'new.py').touch()
        self.assertEqual(self.check('--expect-head', self.head, '--paths', 'file.py'), 1)
        self.plan.assert_not_called()
        self.execute.assert_not_called()
        self.assertFalse(self.logs.exists())

    def test_clean_candidate_can_focus_on_a_tracked_file(self):
        self.assertEqual(self.check('--expect-head', self.head, '--paths', 'file.py'), 0)
        self.execute.assert_called_once()
        self.assertEqual(self.summary()['scope']['expect_head'], self.head)

    def test_index_drift_in_final_check_cannot_pass_even_if_files_match_head(self):
        def stage(*args, **kwargs):
            self.file.write_bytes(b'new')
            dev.git('add', '.', root=self.root)
            self.file.write_bytes(b'old')
            return True

        self.execute.side_effect = stage
        self.assertEqual(self.check('--expect-head', self.head), 1)
        self.assertEqual(self.summary()['status'], 'stale')
        self.assertFalse(self.summary()['passed'])

    def test_empty_plan_still_rechecks_expected_head(self):
        def plan(*args, **kwargs):
            self.file.write_bytes(b'late')
            return [], []

        self.plan.side_effect = plan
        self.assertEqual(self.check('--expect-head', self.head), 1)
        self.execute.assert_not_called()


if __name__ == '__main__':
    unittest.main()
