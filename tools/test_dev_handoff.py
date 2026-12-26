"""End-to-end check summaries and handoffs with tiny Git checkouts and fake builds."""
import contextlib, io, json, pathlib, sys, tempfile, unittest
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import dev


class Handoff(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        base = pathlib.Path(tmp.name).resolve()
        self.logs = base / 'logs'
        self.root = base / 'checkout'
        self.root.mkdir()
        self.file = self.root / 'file.py'
        self.file.write_bytes(b'old')
        dev.git('init', '-q', root=self.root)
        dev.git('add', '.', root=self.root)
        dev.git('-c', 'user.name=Test', '-c', 'user.email=test@example.invalid',
                '-c', 'commit.gpgSign=false', 'commit', '-qm', 'fixture', root=self.root)
        self.file.write_bytes(b'new')
        for patch in (mock.patch.object(dev, 'ROOT', self.root),
                      mock.patch.object(dev, 'default_log_root', return_value=self.logs),
                      mock.patch.object(dev.build_lock, 'end_children_with_me')):
            patch.start()
            self.addCleanup(patch.stop)

    def check(self, *args, execute=None, checks=None, select=None):
        planned = checks or [dev.Check('tools-py', 'tools')]
        with mock.patch.object(dev, 'plan', side_effect=select, return_value=(planned, [])), \
                mock.patch.object(dev, 'stage_groups', return_value=[]), \
                mock.patch.object(dev, 'execute', side_effect=execute, return_value=True), \
                contextlib.redirect_stdout(io.StringIO()):
            return dev.main(['check', '--base', 'HEAD', *args])

    def handoff(self, *args, code=0):
        with contextlib.redirect_stdout(io.StringIO()) as out:
            self.assertEqual(dev.main(['handoff', '--json', *args]), code)
        return json.loads(out.getvalue())

    def test_same_head_changed_bytes_and_new_untracked_file_invalidate_results(self):
        self.assertEqual(self.check('--local'), 0)
        data = self.handoff()
        self.assertTrue(data['passed'])
        self.assertEqual(data['scope']['merge_base'], data['head'])
        self.assertEqual(data['paths'], ['file.py'])
        self.assertEqual(data['platform'], sys.platform)
        self.file.write_bytes(b'NEW')
        self.assertEqual(self.handoff(code=1)['status'], 'stale')
        self.file.write_bytes(b'new')
        self.assertEqual(self.handoff()['status'], 'passed')
        (self.root / 'new.py').touch()
        self.assertFalse(self.handoff(code=1)['passed'])

    def test_missing_and_old_summaries_give_a_machine_readable_next_step(self):
        self.assertEqual(self.handoff(code=2)['status'], 'unavailable')
        path = self.root.parent / 'old.json'
        path.write_text('{"passed": true}')
        self.assertFalse(self.handoff(str(path), code=2)['passed'])

    def test_skipped_and_compile_only_checks_stay_visible(self):
        checks = [dev.Check('host', 'host', ['one'], check_only=['two']), dev.Check('app', 'gradle')]
        self.assertEqual(self.check('--local', '--elsewhere', 'app', '--paths', 'file.py', checks=checks), 0)
        data = self.handoff(code=1)
        self.assertEqual(data['status'], 'partial')
        self.assertEqual(data['scope']['paths'], ['file.py'])
        self.assertEqual(data['checks'][0]['coverage'], 'test')
        self.assertEqual(data['checks'][0]['check_only'], ['two'])
        self.assertEqual(data['remaining'], ['app'])
        self.assertIn('app', data['next'])
        self.check('--fast', checks=[dev.Check('host', 'host', ['one'])])
        self.assertEqual(self.handoff()['checks'][0]['coverage'], 'compile')

    def test_an_interrupted_run_supersedes_an_old_pass_and_keeps_finished_steps(self):
        self.check()
        with self.assertRaises(KeyboardInterrupt):
            self.check(checks=[dev.Check('one', 'tools'), dev.Check('two', 'tools')],
                       execute=[True, KeyboardInterrupt()])
        data = self.handoff(code=1)
        self.assertEqual(data['status'], 'incomplete')
        self.assertEqual(data['remaining'], ['two'])
        self.assertEqual(data['checks'][0]['result'], 'PASS')
        self.assertFalse(data['passed'])

    def test_same_named_worktrees_never_share_a_pass(self):
        self.check()
        folder = self.logs / 'checkout'
        other = folder / '9999' / 'summary.json'
        other.parent.mkdir()
        other.write_text(json.dumps(dict(self.handoff(), worktree='a different checkout')))
        self.assertEqual(self.handoff()['worktree'], str(self.root))
        self.assertEqual(self.handoff(str(other.parent), code=1)['status'], 'stale')

    def test_edits_during_execution_mark_a_run_stale(self):
        def edit(*args, **kwargs):
            self.file.unlink()
            return True

        self.assertEqual(self.check(execute=edit), 1)
        data = self.handoff(code=1)
        self.assertEqual(data['status'], 'stale')
        self.assertFalse(data['passed'])

    def test_file_added_while_selecting_checks_does_not_inherit_their_pass(self):
        def select(*args, **kwargs):
            (self.root / 'late.py').touch()
            return [dev.Check('one', 'tools')], []

        self.assertEqual(self.check(select=select), 1)
        self.assertEqual(self.handoff(code=1)['status'], 'stale')

    def test_an_explicit_ignored_file_still_matters(self):
        (self.root / '.gitignore').write_text('ignored.py\n')
        ignored = self.root / 'ignored.py'
        ignored.touch()
        self.check('--paths', 'ignored.py')
        ignored.write_bytes(b'changed')
        self.assertEqual(self.handoff(code=1)['status'], 'stale')

    def test_deleted_base_is_stale(self):
        dev.git('branch', 'other', root=self.root)
        self.check('--base', 'other')
        dev.git('branch', '-d', 'other', root=self.root)
        self.assertEqual(self.handoff(code=1)['status'], 'stale')

    def test_a_nested_checkout_prevents_reuse_without_failing_the_checks(self):
        dev.git('init', '-q', 'nested', root=self.root)
        self.assertEqual(self.check('--paths', 'file.py'), 0)
        self.assertEqual(self.handoff(code=1)['status'], 'unverified')

    def test_failure_points_to_the_log_without_embedding_it(self):
        self.assertEqual(self.check(execute=[False]), 1)
        data = self.handoff(code=1)
        self.assertEqual(data['status'], 'failed')
        self.assertIn('tools-py.log', data['next'])
