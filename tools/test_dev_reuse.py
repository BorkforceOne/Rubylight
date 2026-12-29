"""Check duplicate scheduling and invalidation with real Git and locks but no builds."""
import concurrent.futures, contextlib, io, json, os, pathlib, shutil, sys, tempfile, threading, unittest
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import dev
import dev_reuse


class Reuse(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.template = pathlib.Path(cls.enterClassContext(tempfile.TemporaryDirectory())).resolve()

        def git(*args):
            return dev.git(*args, root=cls.template).strip()

        git('init', '-q')
        git('config', 'user.name', 'Test')
        git('config', 'user.email', 'test@example.invalid')
        git('config', 'commit.gpgSign', 'false')
        for version in ('base', 'candidate'):
            (cls.template / 'file.py').write_bytes(version.encode())
            git('add', '.')
            git('commit', '-qm', version)
        git('branch', 'base', 'HEAD~')
        cls.head = git('rev-parse', 'HEAD')

    def setUp(self):
        temp = pathlib.Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        # Cases change branch refs, ignore rules and files. Isolate all three.
        self.root = shutil.copytree(self.template, temp / 'checkout')
        self.logs = temp / 'logs' / self.root.name
        self.enterContext(mock.patch.object(dev, 'ROOT', self.root))
        self.enterContext(mock.patch.object(dev, 'default_log_root', return_value=self.logs.parent))
        self.enterContext(mock.patch.object(dev.build_lock, 'end_children_with_me'))
        self.plan = self.enterContext(mock.patch.object(dev, 'plan', return_value=([dev.Check('tools', 'tools')], [])))
        self.execute = self.enterContext(mock.patch.object(dev, 'execute', return_value=True))
        self.out = self.enterContext(contextlib.redirect_stdout(io.StringIO()))
        self.err = self.enterContext(contextlib.redirect_stderr(io.StringIO()))

    def git(self, *args):
        return dev.git(*args, root=self.root).strip()

    def check(self, *extra):
        return dev.main(['check', '--local', '--base', 'base', '--expect-head', self.head, '--reuse', *extra])

    def latest(self):
        return max(self.logs.glob('*/summary.json'))

    def test_require_combined_clean_local_with_default_directories(self):
        for args in (['--fast'], ['--paths'], ['--elsewhere', 'tools'], ['--log-dir', 'other'], ['--dry-run'],
                     ['--pool', 'other'], ['--target-dir', 'other'], ['--lock-directory', 'other'],
                     ['--fresh-dependencies'], ['--lock-timeout', 'inf'], ['--lock-timeout', 'nan']):
            with self.subTest(args=args), self.assertRaises(SystemExit):
                self.check(*args)
        for args in (['--local'], ['--expect-head', self.head]):
            with self.assertRaises(SystemExit):
                dev.main(['check', '--reuse', *args])
        (self.root / 'new.py').touch()
        self.assertEqual(self.check(), 1)
        self.execute.assert_not_called()

    def test_only_latest_verified_pass_reused_and_no_extra_summary(self):
        self.assertEqual(self.check(), 0)
        first = self.latest()
        with mock.patch.dict(os.environ, SHLVL='42', CODEX_THREAD_ID='another', CODEX_TOOL_CALL_ID='later',
                             ANTIGRAVITY_SOURCE_METADATA='{"stepIndex":99}', T3CODE_THREAD_ID='thr-2',
                             CLAUDE_SESSION_ID='sess-2', PWD='/other', OLDPWD='/prev'):
            self.assertEqual(self.check(), 0)
        self.assertIn(f'Logs: {first.parent}', self.out.getvalue())
        self.assertEqual([first], list(self.logs.glob('*/summary.json')))
        self.execute.assert_called_once()
        self.assertEqual(dev.main(['check', '--local', '--base', 'base', '--paths', 'file.py']), 0)
        self.assertEqual(self.check(), 0)
        self.assertEqual(self.execute.call_count, 3)
        latest = self.latest()
        latest.write_text('{')
        self.assertEqual(self.check(), 0)
        self.assertEqual(self.execute.call_count, 4)

    def test_selection_options_and_environment_cannot_cross(self):
        self.assertEqual(self.check(), 0)
        self.plan.return_value = ([dev.Check('tools', 'tools', ['test_new.py'])], [])
        self.assertEqual(self.check(), 0)
        self.assertEqual(self.check('--incremental'), 0)
        with mock.patch.dict(os.environ, RUBYLIGHT_NEXTEST_PROFILE='changed'):
            self.assertEqual(self.check('--incremental'), 0)
            self.assertEqual(self.check('--incremental'), 0)
            with mock.patch.object(dev_reuse.platform, 'uname', return_value=('other',)):
                self.assertEqual(self.check('--incremental'), 0)
        self.assertEqual(self.execute.call_count, 5)

    def test_changed_ignored_install_or_local_configuration_invalidates_pass(self):
        (self.root / '.git/info/exclude').write_text('www/node_modules/\nwww/.npmrc\n')
        npm = self.root / 'www/node_modules'
        npm.mkdir(parents=True)
        (npm / '.package-lock.json').write_bytes(b'installed')
        self.plan.return_value = ([dev.Check('www', 'web')], [])
        with mock.patch.object(dev, 'stage_groups', return_value=[]):
            self.assertEqual(self.check(), 0)
            (npm / '.package-lock.json').write_bytes(b'changed')
            self.assertEqual(self.check(), 0)
            (npm.parent / '.npmrc').write_bytes(b'changed')
            self.assertEqual(self.check(), 0)
            self.assertEqual(self.check(), 0)
        self.assertEqual(self.execute.call_count, 3)

    def test_lowercase_npm_config_resolved_from_web_directory(self):
        config = self.root / 'www/config'
        config.parent.mkdir()
        (self.root / '.git/info/exclude').write_text('www/config\n')
        with mock.patch.dict(os.environ, npm_config_userconfig='config'):
            for value in ('first', 'first', 'other'):
                config.write_text(value)
                self.assertEqual(self.check(), 0)
        self.assertEqual(self.execute.call_count, 2)

    def test_install_changed_at_lane_release_never_gets_a_receipt(self):
        (self.root / '.git/info/exclude').write_text('www/node_modules/\n')
        installed = self.root / 'www/node_modules/.package-lock.json'
        installed.parent.mkdir(parents=True)
        installed.write_bytes(b'tested')
        self.plan.return_value = ([dev.Check('www', 'web')], [])

        @contextlib.contextmanager
        def lane(*a, **k):
            yield mock.Mock(waited=0, taken={})
            installed.write_bytes(b'replaced')

        with mock.patch.object(dev, 'StageLease', side_effect=lane):
            self.assertEqual(self.check(), 1)
        self.assertEqual(json.loads(self.latest().read_text())['status'], 'stale')
        self.assertFalse(list(self.logs.glob('*.passed')))

    def test_updated_base_tip_is_stale_even_with_unchanged_merge_base(self):
        other = self.git('commit-tree', 'HEAD^{tree}', '-p', 'base', '-m', 'other')
        self.assertEqual(self.check(), 0)
        self.git('update-ref', 'refs/heads/base', other)
        self.assertEqual(self.check(), 0)
        self.assertEqual(self.execute.call_count, 2)
        self.execute.side_effect = lambda *a, **k: self.git('update-ref', 'refs/heads/base', 'HEAD~') or True
        self.assertEqual(self.check('--keep-going'), 1)
        self.assertEqual(json.loads(self.latest().read_text())['status'], 'stale')

    def test_drift_during_execution_stops_pending_checks_and_invalidates_the_summary(self):
        def change(*a, **k):
            os.environ['RUBYLIGHT_NEXTEST_PROFILE'] = 'another'
            return True

        self.plan.return_value[0].append(dev.Check('release', 'python'))
        self.execute.side_effect = change
        with mock.patch.dict(os.environ, RUBYLIGHT_NEXTEST_PROFILE='local'):
            self.assertEqual(self.check(), 1)
        self.execute.assert_called_once()
        data = json.loads(self.latest().read_text())
        self.assertEqual(data['status'], 'stale')
        self.assertEqual(data['remaining'], ['release'])

    def test_empty_plan_is_not_a_verified_pass(self):
        self.plan.return_value = ([], ['file.py'])
        self.assertEqual(self.check(), 1)
        self.execute.assert_not_called()

    def test_partial_run_never_reused_or_reported_as_success(self):
        self.plan.return_value[0].append(dev.Check('app', 'gradle', skip='unavailable'))
        for _ in range(2):
            self.assertEqual(self.check(), 1)
        self.assertEqual(self.execute.call_count, 2)
        self.assertFalse(list(self.logs.glob('*.passed')))

    def test_occupied_lock_times_out_without_taking_it_or_reusing_a_pass(self):
        self.assertEqual(self.check(), 0)
        slot = dev.build_lock.HandleSlot(next(self.logs.glob('*.lock')))
        self.assertTrue(slot.try_take('live'))
        try:
            self.assertEqual(self.check('--lock-timeout', '0'), 1)
            self.assertIn('still busy', self.err.getvalue())
            self.assertEqual(self.check('--lock-timeout', '0'), 1)
        finally:
            slot.release()
        self.execute.assert_called_once()

    def concurrent_requests(self, result):
        active, queued = threading.Event(), threading.Event()

        def run(*a, **k):
            active.set()
            self.assertTrue(queued.wait(10))
            if isinstance(result, BaseException):
                raise result
            return result

        self.execute.side_effect = run
        with concurrent.futures.ThreadPoolExecutor(2) as pool, \
                mock.patch.object(dev.build_lock.HandleSlot, 'holder', side_effect=lambda: queued.set() or 'owner'):
            owner = pool.submit(self.check)
            self.assertTrue(active.wait(10))
            follower = pool.submit(self.check, '--lock-timeout', '10')
            if isinstance(result, BaseException):
                self.assertIs(owner.exception(), result)
            else:
                self.assertEqual(owner.result(), int(not result))
            self.assertEqual(follower.result(), int(result is not True))
        self.execute.assert_called_once()
        self.assertEqual(len(list(self.logs.glob('*/summary.json'))), 1)

    def test_concurrent_success_runs_once(self):
        self.concurrent_requests(True)

    def test_concurrent_failure_runs_once_then_later_request_retries(self):
        self.concurrent_requests(False)
        self.assertIn('failed', self.err.getvalue())
        self.execute.side_effect = None
        self.assertEqual(self.check(), 0)
        self.assertEqual(self.execute.call_count, 2)

    def test_interrupted_owner_releases_lock_without_claiming_success(self):
        self.concurrent_requests(KeyboardInterrupt())
        self.assertIn('incomplete', self.err.getvalue())
        self.execute.side_effect = None
        self.assertEqual(self.check(), 0)
        self.assertEqual(self.execute.call_count, 2)


if __name__ == '__main__':
    unittest.main()
