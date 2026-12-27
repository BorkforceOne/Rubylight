"""Offline team handoffs across tiny, temporary Git worktrees."""
import concurrent.futures, contextlib, io, json, pathlib, sys, tempfile, unittest
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import build_lock, dev, dev_team


class Team(unittest.TestCase):
    def setUp(self):
        base = pathlib.Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.root, self.cache = base / 'repo', base / 'cache'
        self.root.mkdir()
        dev.git('init', '-q', root=self.root)
        self.commit(self.root)
        self.enterContext(mock.patch.object(dev, 'ROOT', self.root))
        self.enterContext(mock.patch.object(build_lock, 'default_directory', return_value=self.cache))

    def commit(self, root):
        dev.git('-c', 'user.name=Test', '-c', 'user.email=test@example.invalid',
                '-c', 'commit.gpgSign=false', 'commit', '-qm', 'fixture', '--allow-empty', root=root)

    def claim(self, name='ui', *paths, owner='alice', batch='wave'):
        return dev.main(['team', 'claim', batch, name, '--owner', owner, '--tests', 'smoke',
                         '--paths', *(paths or ['app/ui'])])

    def update(self, *args, name='ui', owner='alice'):
        return dev.main(['team', 'update', 'wave', name, '--owner', owner, *args])

    def done(self):
        self.update('--status', 'done', '--changes', 'app/ui', '--checks', 'PASS smoke, skipped device',
                    '--risks', 'needs review', '--log', '/logs/smoke')

    def page(self):
        with contextlib.redirect_stdout(io.StringIO()) as out:
            self.assertEqual(dev.main(['team', 'show', 'wave', '--json']), 0)
        return json.loads(out.getvalue())

    @contextlib.contextmanager
    def rejected(self):
        with self.assertRaises(SystemExit) as exc, contextlib.redirect_stderr(io.StringIO()):
            yield
        self.assertEqual(exc.exception.code, 2)

    def test_shared_page_records_actual_checkout_and_rechecks_drift(self):
        other = self.root.parent / 'other'
        dev.git('worktree', 'add', '-q', '--detach', str(other), root=self.root)
        with mock.patch.object(dev, 'ROOT', other):
            self.claim()
        with self.rejected():
            self.claim('backend', 'APP\\ui/subdir', owner='bob')
        self.commit(other)
        file = other / 'uncommitted'
        file.write_text('v1')
        self.done()
        row, = self.page()['tasks']
        self.assertEqual(row['status'], 'done')
        self.assertEqual(row['head'], dev.git('rev-parse', 'HEAD', root=other).strip())
        self.assertTrue(row['dirty'])
        self.assertEqual(row['log'], '/logs/smoke')
        self.assertEqual(row['worktree'], str(other))
        with contextlib.redirect_stdout(io.StringIO()) as out:
            dev.main(['team', 'show', 'wave'])
        self.assertIn('skipped device', out.getvalue())
        self.assertIn('needs review', out.getvalue())
        file.write_text('v2')
        self.update('--output-tokens', '5')
        self.assertEqual(self.page()['tasks'][0]['status'], 'stale')
        self.done()
        self.commit(other)
        self.assertEqual(self.page()['tasks'][0]['status'], 'stale')
        other.rename(self.root.parent / 'moved')
        row, = self.page()['tasks']
        self.assertEqual((row['reported_status'], row['status']), ('done', 'unavailable'))

    def test_blocked_reserves_scope_until_done_and_reopen_rechecks(self):
        self.claim()
        for args in [('--status', 'blocked'), ('--status', 'done'), ('--checks', 'PASS')]:
            with self.rejected():
                self.update(*args)
        with self.rejected():
            self.update('--status', 'active', owner='bob')
        self.update('--status', 'blocked', '--risks', 'waiting for laptop')
        with self.rejected():
            self.claim('backend', 'app', owner='bob')
        self.claim('icons', 'app/ui-icons')
        self.claim('ui', 'app', batch='another')
        self.done()
        self.claim('next', 'app/ui', owner='bob')
        with self.rejected():
            self.update('--status', 'active')

    def test_usage_totals_only_include_reporters_and_replace_previous_counts(self):
        self.claim()
        self.claim('backend', 'host')
        for _ in range(2):
            self.update('--input-tokens', '20', '--cached-tokens', '10', '--messages', '0')
        self.update('--input-tokens', '25')
        self.update('--input-tokens', '6', '--output-tokens', '4', name='backend')
        with self.rejected():
            self.update('--messages', '-1')
        self.assertEqual(self.page()['usage'], dict(input_tokens=dict(total=31, reported=2),
                         cached_tokens=dict(total=10, reported=1), messages=dict(total=0, reported=1),
                         compactions=dict(total=None, reported=0), output_tokens=dict(total=4, reported=1)))

    def test_concurrent_claims_preserve_each_task(self):
        with concurrent.futures.ThreadPoolExecutor(4) as pool:
            list(pool.map(lambda i: self.claim(f't{i}', f'app/{i}'), range(4)))
        self.assertEqual(len(self.page()['tasks']), 4)

    def test_invalid_claims_and_missing_page_never_create_state(self):
        with self.rejected():
            self.page()
        for path in ('../outside', '/root', 'C:\\', '.', 'a/*', 'a\nb'):
            with self.rejected():
                self.claim('ui', path)
        with self.rejected():
            self.claim(batch='../bad')
        self.assertFalse(self.cache.exists())

    def test_scope_and_storage_are_bound_to_this_checkout_family(self):
        other = self.root.parent / 'other'
        dev.git('init', '-q', str(other), root=self.root)
        self.commit(other)
        with self.rejected():
            self.claim('backend', 'app', '--worktree', str(other))
        with mock.patch.object(build_lock, 'default_directory', return_value=self.root), self.rejected():
            self.claim()
        self.assertFalse((self.root / 'unified').exists())

    def test_corruption_and_oversize_notes_do_not_replace_page(self):
        self.claim()
        with self.rejected():
            self.update('--status', 'blocked', '--risks', 'x' * 241)
        path = dev_team.state_path('wave')
        corrupt = json.loads(path.read_text())
        corrupt['tasks']['ui']['status'] = 'untrusted text'
        for text in ('{', json.dumps(corrupt)):
            path.write_text(text)
            with self.rejected():
                self.claim('two', 'docs')
            with self.assertRaises(ValueError):
                dev_team.report('wave')
            self.assertEqual(path.read_text(), text)


if __name__ == '__main__':
    unittest.main()
