"""Frozen handoffs and laptop evidence must precede any explicit dispatch."""
import contextlib, io, pathlib, sys, tempfile, unittest
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import dev, dev_batch, dev_handoff, dev_team, ci


class Batch(unittest.TestCase):
    def setUp(self):
        root = pathlib.Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.enterContext(mock.patch.object(dev, 'ROOT', root))
        dev.git('init', '-q', root=root)
        dev.git('-c', 'user.name=Test', '-c', 'user.email=test@example.invalid',
                '-c', 'commit.gpgSign=false', 'commit', '-qm', 'batch', '--allow-empty', root=root)
        self.head = dev.git('rev-parse', 'HEAD', root=root).strip()
        self.row = dict(task='client', status='done', head=self.head, dirty=False)
        self.enterContext(mock.patch.object(dev_team, 'report', return_value=dict(tasks=[self.row])))
        self.local = self.enterContext(mock.patch.object(dev, 'main', return_value=0))
        self.ci = self.enterContext(mock.patch.object(ci, 'main', return_value=3))
        self.data = dict(status='passed', head=self.head, scope=dict(base='origin/main', expect_head=self.head))
        self.read = self.enterContext(mock.patch.object(dev_handoff, 'read_summary', return_value=self.data))
        self.enterContext(contextlib.redirect_stdout(io.StringIO()))
        self.enterContext(contextlib.redirect_stderr(io.StringIO()))
        self.resume = ['--windows', 'logs', '--dispatch-macs']

    def batch(self, *args):
        return dev_batch.main(['wave', '--expect-head', self.head, *args])

    def test_run_once_then_resume_with_approval_to_dispatch_specific_checks(self):
        self.assertEqual(self.batch(), 0)
        self.local.assert_called_once_with(['check', '--local', '--reuse', '--base', 'origin/main',
                                            '--expect-head', self.head])
        self.assertEqual(self.batch('--windows', 'logs'), 0)
        self.ci.assert_not_called()
        self.assertEqual(self.batch(*self.resume), 3)
        self.local.assert_called_once()
        self.ci.assert_called_once_with(['wip/wave', '--resume', '--events', '--expect-head', self.head,
                                         '--dispatch', 'macos,ios'])

    def test_unintegrated_changes_or_missing_checks_never_dispatch(self):
        for change in (dict(status='active'), dict(status='stale'), dict(dirty=True), dict(head='a' * 40)):
            with mock.patch.dict(self.row, change):
                self.assertEqual(self.batch(*self.resume), 2)
        self.read.assert_not_called()
        for change in (dict(status='partial'), dict(head='a' * 40), dict(scope=dict(base='other'))):
            with mock.patch.dict(self.data, change):
                self.assertEqual(self.batch(*self.resume), 2)
        self.read.side_effect = ValueError('bad Windows evidence')
        self.assertEqual(self.batch(*self.resume), 2)
        self.ci.assert_not_called()
        self.local.assert_not_called()
