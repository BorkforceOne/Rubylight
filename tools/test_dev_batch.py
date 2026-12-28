"""Frozen handoffs and laptop evidence must precede any explicit dispatch."""
import contextlib, io, json, os, pathlib, sys, tempfile, unittest
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import dev, dev_batch, dev_handoff, dev_team


class Batch(unittest.TestCase):
    def setUp(self):
        temp = pathlib.Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        root = temp / 'checkout'
        root.mkdir()
        self.logs = temp / 'logs' / root.name
        self.windows = temp / 'windows.json'
        self.cargo = temp / 'cargo'
        self.cargo.mkdir()
        self.enterContext(mock.patch.dict(os.environ, CARGO_HOME=str(self.cargo)))
        self.enterContext(mock.patch.object(dev, 'ROOT', root))
        self.enterContext(mock.patch.object(dev, 'default_log_root', return_value=self.logs.parent))
        self.enterContext(mock.patch.object(dev.build_lock, 'end_children_with_me'))
        self.enterContext(mock.patch.object(dev_handoff, 'sys', platform='linux'))
        dev.git('init', '-q', root=root)
        dev.git('-c', 'user.name=Test', '-c', 'user.email=test@example.invalid',
                '-c', 'commit.gpgSign=false', 'commit', '-qm', 'batch', '--allow-empty', root=root)
        dev.git('update-ref', 'refs/remotes/origin/main', 'HEAD', root=root)
        self.head = dev.git('rev-parse', 'HEAD', root=root).strip()
        self.row = dict(task='client', status='done', head=self.head, dirty=False)
        self.enterContext(mock.patch.object(dev_team, 'report', return_value=dict(tasks=[self.row])))
        self.local = self.enterContext(mock.patch.object(dev, 'main', wraps=dev.main))
        self.ci = self.enterContext(mock.patch.object(dev_batch.subprocess, 'call', return_value=3))
        self.enterContext(mock.patch.object(dev, 'execute', return_value=True))
        self.linux = [dev.Check('tools', 'tools')]
        self.remote = self.linux.copy()
        self.enterContext(mock.patch.object(dev, 'plan', side_effect=lambda *a, **k: (
            self.remote if k.get('platform') == 'win32' else self.linux, [])))
        self.enterContext(contextlib.redirect_stdout(io.StringIO()))
        self.enterContext(contextlib.redirect_stderr(io.StringIO()))
        self.resume = ['--windows', str(self.windows), '--dispatch-macs']

    def batch(self, *args):
        return dev_batch.main(['wave', '--expect-head', self.head, *args])

    def pair(self, partial=False):
        if partial:
            self.linux.append(dev.Check('host-windows', 'host', ['win'], skip='windows-only: win'))
            self.remote.append(dev.Check('host', 'host', ['win']))
        self.assertEqual(self.batch(), int(partial))
        self.summary = next(self.logs.glob('*/summary.json'))
        data = json.loads(self.summary.read_text())
        data.update(platform='win32', checks=[dict(dev_handoff.selection(c, False), result='PASS', time='1 s',
                    detail=c.describe()) for c in self.remote], remaining=[], status='passed')
        self.windows.write_text(json.dumps(data))

    def test_run_once_then_resume_with_approval_to_dispatch_specific_checks(self):
        self.pair()
        self.local.assert_called_once_with(['check', '--local', '--reuse', '--base', 'origin/main',
                                            '--expect-head', self.head])
        self.assertEqual(self.batch('--windows', str(self.windows)), 0)
        self.ci.assert_not_called()
        slot = dev.build_lock.HandleSlot(next(self.logs.glob('*.lock')))
        self.ci.side_effect = lambda *a, **k: 3 if slot.busy() else 1
        self.assertEqual(self.batch(*self.resume), 3)
        self.assertFalse(slot.busy())
        self.local.assert_called_once()
        self.ci.assert_called_once_with([sys.executable, '-B', str(dev.ROOT / 'tools' / 'ci.py'), 'wip/wave',
                                         '--resume', '--events', '--expect-head', self.head,
                                         '--dispatch', 'macos,ios'], cwd=dev.ROOT)

    def test_batch_requires_both_windows_halves(self):
        self.pair(partial=True)
        data = json.loads(self.windows.read_text())
        files = []
        for half in ('rust', 'rest'):
            skipped = [c.name for c in self.remote if dev.check_half(c) != half]
            rows = [dict(c, result='SKIP', detail='made by another run of this commit')
                    if c['name'] in skipped else c for c in data['checks']]
            path = self.windows.with_name(half + '.json')
            path.write_text(json.dumps(dict(data, half=half, checks=rows, remaining=skipped,
                                            elsewhere=sorted(skipped), status='partial')))
            files.append(str(path))
        self.assertEqual(self.batch('--windows', files[0]), 2)
        self.assertEqual(self.batch('--windows', *files), 0)

    def test_unintegrated_changes_or_missing_checks_never_dispatch(self):
        for change in (dict(status='active'), dict(status='stale'), dict(dirty=True), dict(head='a' * 40)):
            with mock.patch.dict(self.row, change):
                self.assertEqual(self.batch(*self.resume), 2)
        self.local.assert_not_called()
        self.pair()
        data = json.loads(self.windows.read_text())
        for change in (dict(status='partial'), dict(head='a' * 40), dict(scope=dict(base='other'))):
            self.windows.write_text(json.dumps(dict(data, **change)))
            self.assertEqual(self.batch(*self.resume), 2)
        self.windows.write_text('{')
        self.assertEqual(self.batch(*self.resume), 2)
        self.ci.assert_not_called()

    def test_only_matching_windows_coverage_can_complete_a_partial_receipt(self):
        self.pair(partial=True)
        self.assertEqual(json.loads(self.summary.read_text())['status'], 'partial')
        self.assertEqual(self.batch(*self.resume), 3)
        self.remote.pop()
        self.assertEqual(self.batch(*self.resume), 2)
        self.ci.assert_called_once()

    def test_busy_or_changed_environment_blocks_dispatch(self):
        config = self.cargo / 'config.toml'
        config.write_bytes(b'[build]')
        self.pair()
        slot = dev.build_lock.HandleSlot(next(self.logs.glob('*.lock')))
        self.assertTrue(slot.try_take('active'))
        try:
            self.assertEqual(self.batch(*self.resume), 2)
        finally:
            slot.release()
        stamp = config.stat().st_mtime_ns
        config.write_bytes(b'[alias]')
        os.utime(config, ns=(stamp, stamp))
        self.assertEqual(self.batch(*self.resume), 2)
        self.ci.assert_not_called()

    def test_newer_interrupted_or_failed_run_supersedes_receipt(self):
        self.pair()
        newer = self.logs / 'z-last'
        newer.mkdir()
        self.assertEqual(self.batch(*self.resume), 2)
        for status in ('incomplete', 'failed'):
            data = json.loads(self.summary.read_text())
            (newer / 'summary.json').write_text(json.dumps(dict(data, status=status)))
            self.assertEqual(self.batch(*self.resume), 2)
        self.ci.assert_not_called()
