"""Offline checks for topic advice and change coverage in dev.py plan."""
import contextlib, dataclasses, io, json, pathlib, sys, tempfile, unittest
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import code_map, dev, dev_plan  # noqa: E402


def cli(*args):
    out = io.StringIO()
    with contextlib.redirect_stdout(out):
        code = dev.main(['plan', *args])
        if code:
            raise AssertionError(f'plan returned {code}: {out.getvalue()}')
    return json.loads(out.getvalue()) if '--json' in args else out.getvalue()


class Topic(unittest.TestCase):
    def setUp(self):
        self.root = pathlib.Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.enterContext(mock.patch.object(dev, 'ROOT', self.root))
        dev.git('init', '-q', root=self.root)
        for name in ('tools/parse.py', 'tools/test_parse.py', 'tools/test_other.py', 'README.md',
                     'client/app/src/main/java/ui/Card.java', 'client/app/src/test/java/ui/CardTest.java',
                     '.agents/skills/nightjar-parity/SKILL.md'):
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.touch()
        (self.root / 'tools/parse.py').write_text('"""Recognise custom timestamps."""\n', encoding='utf-8')
        dev.git('add', '.', root=self.root)
        dev.git('-c', 'user.name=Test', '-c', 'user.email=test@example.invalid',
                '-c', 'commit.gpgSign=false', 'commit', '-qm', 'fixture', root=self.root)

    def test_clean_checkout_suggests_a_test_from_a_header_without_requiring_it(self):
        data = cli('custom', 'timestamps', '--base', 'HEAD', '--json')
        self.assertEqual(data['required']['paths'], [])
        self.assertEqual(data['required']['local'], [])
        self.assertEqual(data['required']['skipped'], [])
        self.assertEqual(data['files'][0]['path'], 'tools/parse.py')
        self.assertIn('test-suite tools --pattern test_parse.py', data['suggested']['first_command'])
        self.assertTrue(data['suggested']['first_reason'])

    def test_topic_cannot_hide_or_expand_the_diff(self):
        (self.root / 'README.md').unlink()
        (self.root / 'notes.md').touch()
        with mock.patch.object(dev, 'android_sdk_dir', return_value=None):
            data = cli('Android', 'Card', '--base', 'HEAD', '--json')
        self.assertEqual(data['required']['paths'], ['README.md', 'notes.md'])
        self.assertEqual([c['name'] for c in data['required']['local']], ['www'])
        self.assertEqual(data['required']['skipped'], [])
        self.assertEqual(data['suggested']['paths'], ['client/app/src/main/java/ui/Card.java'])
        self.assertIn('nightjar-parity', data['skills'][0]['path'])

    def test_paths_replaces_diff_and_expands_directories_and_empty_lists(self):
        with mock.patch.object(dev, 'changed', side_effect=AssertionError('unexpected diff')):
            result = cli('--base', 'missing', '--paths', 'tools', '--json')
            self.assertEqual(result['required']['paths'], ['tools/parse.py', 'tools/test_other.py', 'tools/test_parse.py'])
            self.assertEqual(cli('--paths', '--json')['required']['paths'], [])
            with self.assertRaisesRegex(SystemExit, 'outside this checkout'):
                cli('--paths', '../elsewhere')

    def test_unknown_topic_and_unchecked_paths_are_visible(self):
        text = cli('zznosuchthing', '--paths', 'client/app/unknown.txt')
        self.assertIn('No code match', text)
        self.assertIn('No check  client/app/unknown.txt', text)
        self.assertNotIn('First', text)

    def test_look_past_architecture_only_hit_for_a_focused_test(self):
        with mock.patch.object(dev_plan, 'search', return_value=['client/app/src/main/jni/Card.cpp', 'tools/parse.py']):
            data = cli('Card', '--paths', '--json')
        self.assertEqual(data['suggested']['paths'], ['tools/parse.py'])
        self.assertIn('test_parse.py', data['suggested']['first_command'])

    def test_path_phrase_and_explicit_platform_break_ties_between_policy_and_wrapper(self):
        wrapper = 'client/app/src/main/java/video/DisplayQueueWatch.java'
        policy = 'client/protocol/policy/src/video_queue/display_watch.rs'
        for name in (wrapper, policy):
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text('/** Display queue watch */ class DisplayQueueWatch {}', encoding='utf-8')
        with mock.patch.object(code_map, 'find', return_value=[(10, wrapper), (9, policy)]):
            self.assertEqual(dev_plan.search('video queue display watch', self.root)[0], policy)
            self.assertEqual(dev_plan.search('Android video queue display watch', self.root)[0], wrapper)


class Repository(unittest.TestCase):
    def setUp(self):
        self.enterContext(mock.patch.object(sys, 'platform', 'linux'))
        self.enterContext(mock.patch.object(code_map, 'log', return_value=[]))

    def test_local_and_skipped_checks_preserve_the_selector_including_compile_only(self):
        paths = ['rust/host/web/src/native_api.rs', 'client/protocol/native-api/src/lib.rs',
                 'rust/service/src/main.rs', 'rust/drivers/rubylight-vdisplay/driver/src/copier.rs']
        data = cli('--paths', *paths, '--json')
        actual = data['required']
        checks, unchecked = dev.plan(paths, dev.ROOT, local=True)
        self.assertEqual(actual['local'], [dataclasses.asdict(c) for c in checks if not c.skip])
        self.assertEqual(actual['skipped'], [dataclasses.asdict(c) for c in checks if c.skip])
        self.assertEqual(actual['unchecked'], unchecked)
        self.assertTrue(any(c['check_only'] for c in actual['local']))
        self.assertTrue(any('add-native-endpoint' in row['path'] for row in data['skills']))
        self.assertIn('cargo --client -- test --locked -p rubylight-native-api', actual['first_command'])
        text = cli('--paths', *paths)
        for part in ('compile only', 'host-windows', 'service', 'drivers', 'release-py-win', 'Windows Driver Kit'):
            self.assertIn(part, text)

    def test_windows_input_uses_wincheck_here_and_real_tests_on_windows(self):
        path = 'rust/windows/io/src/input.rs'
        result = cli('--paths', path, '--json')['required']
        self.assertIn('wincheck -p butterpollo-win-io', result['first_command'])
        self.assertIn('compile and lint only', result['first_reason'])
        self.assertIn('libclang', ' '.join(result['prerequisites']))
        self.assertTrue(any(c['name'] == 'host-windows' for c in result['skipped']))
        with mock.patch.object(sys, 'platform', 'win32'):
            result = cli('--paths', path, '--json')['required']
        self.assertIn('cargo -- test --locked -p butterpollo-win-io', result['first_command'])
        self.assertFalse(result['skipped'])

    def test_desktop_pacing_uses_the_client_workspace(self):
        path = 'client/protocol/desktop-media/src/stream/render/pacing.rs'
        result = cli('--paths', path, '--json')
        self.assertIn('cargo --client -- test --locked -p nightjar-desktop-media', result['required']['first_command'])
        self.assertTrue(any('isolated-e2e' in row['path'] for row in result['skills']))

    def test_linux_desktop_setup_names_a_missing_sdl_checkout_only_when_needed(self):
        check = dev.Check('client-protocol', 'client', ['nightjar-policy'], check_only=['nightjar-desktop-media'])
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            sdl = root / 'client/protocol/vendor/sdl3-src/SDL'
            sdl.mkdir(parents=True)
            self.assertIn('git submodule update --init', ' '.join(dev_plan.prerequisites([check], '', root)))
            (sdl / 'CMakeLists.txt').touch()
            self.assertNotIn('git submodule', ' '.join(dev_plan.prerequisites([check], '', root)))

    def test_broad_release_selection_never_points_to_an_unrelated_first_suite(self):
        result = cli('--paths', '.github/workflows/rust-windows.yml', '--json')['required']
        self.assertIn('test-suite tools --pattern test_ci.py', result['first_command'])
        result = cli('--paths', 'rust/release/e2e.py', '--json')['required']
        self.assertIn('check --local --paths rust/release/e2e.py', result['first_command'])

    def test_missing_android_sdk_preserves_the_test_filter_and_skip(self):
        path = 'client/app/src/main/java/com/limelight/ui/LegacyKeyboardInsets.java'
        with mock.patch.object(dev, 'android_sdk_dir', return_value=None):
            text = cli('--paths', path)
        for part in ('Skipped here  app', 'Android SDK unavailable', 'LegacyKeyboardInsetsTest',
                     'after Android SDK setup', 'JDK 21', 'check --local --paths ' + path):
            self.assertIn(part, text)

    def test_shared_change_points_across_the_boundary_and_ignores_deleted_files(self):
        source = 'client/protocol/native-api/src/wake.rs'
        host = 'rust/host/web/src/native_api/wake.rs'
        changed = {source, host, 'client/missing.rs', 'client/protocol/native-api/src/lib.rs',
                   'client/protocol/native-api/src/guests.rs'}
        code_map.log.return_value = [('shared change', changed)]
        result = cli('--paths', source, '--json')
        self.assertIn(host, [r['path'] for r in result['files']])
        self.assertNotIn('client/missing.rs', [r['path'] for r in result['files']])


if __name__ == '__main__':
    unittest.main()
