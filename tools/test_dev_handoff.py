"""End-to-end check summaries and handoffs with tiny Git checkouts and fake builds."""
import contextlib, io, json, pathlib, sys, tempfile, unittest
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import dev
import dev_handoff


class Handoff(unittest.TestCase):
    def setUp(self):
        base = pathlib.Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.logs = base / 'logs'
        self.root = base / 'checkout'
        self.root.mkdir()
        self.file = self.root / 'file.py'
        self.file.write_bytes(b'old')
        dev.git('init', '-q', root=self.root)
        self.commit()
        self.file.write_bytes(b'new')
        self.enterContext(mock.patch.object(dev, 'ROOT', self.root))
        self.enterContext(mock.patch.object(dev, 'default_log_root', return_value=self.logs))
        self.enterContext(mock.patch.object(dev.build_lock, 'end_children_with_me'))

    def commit(self):
        dev.git('add', '.', root=self.root)
        dev.git('-c', 'user.name=Test', '-c', 'user.email=test@example.invalid',
                '-c', 'commit.gpgSign=false', 'commit', '-qm', 'fixture', root=self.root)

    def check(self, *args, execute=None, checks=None, select=None):
        planned = checks or [dev.Check('tools-py', 'tools')]
        with mock.patch.object(dev, 'plan', side_effect=select, return_value=(planned, [])), \
                mock.patch.object(dev, 'stage_groups', return_value=[]), \
                mock.patch.object(dev, 'execute', side_effect=execute, return_value=True), \
                contextlib.redirect_stdout(io.StringIO()) as self.output:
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

    def test_compact_keeps_scope_and_coverage_without_item_lists(self):
        checks = [dev.Check('host', 'host', ['one'], check_only=['two']), dev.Check('app', 'gradle')]
        self.check('--local', '--elsewhere', 'app', '--paths', 'file.py', checks=checks)
        data = self.handoff('--compact', code=1)
        self.assertEqual(data['mode'], 'local')
        self.assertTrue(data['focused'])
        self.assertEqual(data['remaining'], ['app'])
        self.assertEqual(data['checks'], {'host': 'PASS', 'app': 'SKIP'})
        self.assertEqual(data['compile_only'], ['host'])
        self.assertEqual(data['path_count'], 1)
        self.assertNotIn('file.py', json.dumps(data))
        self.assertTrue((pathlib.Path(data['log_dir']) / 'summary.json').is_file())
        self.check('--fast', checks=[dev.Check('host', 'host', ['one'])])
        row = self.handoff('--compact')
        self.assertEqual(row['mode'], 'fast')
        self.assertIn('combined diff', row['next'])

    def test_worktrees_recheck_each_root_and_show_the_latest_failure(self):
        self.check('--local')
        other = self.root.parent / 'second'
        dev.git('worktree', 'add', '-q', '--detach', str(other), root=self.root)
        (other / 'file.py').write_bytes(b'other')
        with mock.patch.object(dev, 'ROOT', other):
            self.check('--local')
            self.check('--local', execute=[False])
        args = ['--worktrees', str(self.root), str(other)]
        rows = self.handoff(*args, code=1)
        self.assertEqual([x['status'] for x in rows], ['passed', 'failed'])
        self.assertIn('tools-py.log', rows[1]['next'])
        self.file.write_bytes(b'changed')
        rows = self.handoff(*args, str(self.root.parent / 'missing'), code=2)
        self.assertEqual([x['status'] for x in rows], ['stale', 'failed', 'unavailable'])
        with contextlib.redirect_stdout(io.StringIO()) as out:
            self.assertEqual(dev.main(['handoff', *args]), 1)
        self.assertIn('stale', out.getvalue())
        self.assertIn('tools-py.log', out.getvalue())

    def test_compact_rejects_malformed_latest_summary_without_falling_back(self):
        self.check('--local')
        bad = self.logs / self.root.name / 'z-last' / 'summary.json'
        bad.parent.mkdir()
        for invalid in ('{"worktree":', '{}'):
            bad.write_text(invalid)
            self.assertEqual(self.handoff('--compact', code=2)['status'], 'unavailable')

    def test_an_interrupted_run_supersedes_an_old_pass_and_keeps_finished_steps(self):
        self.check()
        with self.assertRaises(KeyboardInterrupt):
            self.check(checks=[dev.Check('one', 'tools'), dev.Check('two', 'tools')],
                       execute=[True, KeyboardInterrupt()])
        data = self.handoff(code=1)
        self.assertEqual(data['status'], 'incomplete')
        short = self.handoff('--compact', code=1)
        self.assertEqual(short['status'], 'incomplete')
        self.assertEqual(short['started_at'], data['started_at'])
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

    def pair(self, *extra_paths):
        # A committed host edit with a Windows-only dependant and a service edit
        # that also selects the Windows release tests. Run both real selectors.
        def write(path, body=''):
            file = self.root / path
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_text(body)

        write('Cargo.toml', '[workspace]\nmembers=["rust/host/stream","tests/host"]')
        write('rust/host/stream/Cargo.toml', '[package]\nname="stream"')
        write('tests/host/Cargo.toml', '[package]\nname="integration"\n[dependencies.stream]\npath="../../rust/host/stream"')
        write('tests/interop/Cargo.toml')
        self.commit()
        base = dev.git('rev-parse', 'HEAD', root=self.root).strip()
        for path in ('rust/host/stream/src/lib.rs', 'rust/service/src/main.rs', *extra_paths):
            write(path)
        self.commit()
        plan = dev.plan
        for platform, ref in [('linux', 'HEAD^'), ('win32', base)]:
            with mock.patch.object(dev_handoff, 'sys', platform=platform):
                self.assertEqual(self.check('--local', '--base', ref,
                                            select=lambda *a, **k: plan(*a, platform=platform, **k)), 0)
            run = max((self.logs / 'checkout').glob('*/summary.json'))
            if platform == 'linux':
                self.linux = run
        self.windows = run
        data = json.loads(run.read_text())
        data['worktree'] = r'C:\other\checkout'
        run.write_text(json.dumps(data))
        return data

    def test_halves_partition_every_kind_including_future_checks(self):
        kinds = {'host', 'client', 'service', 'interop', 'gradle', 'future'}
        ran = {}
        for half in ('rust', 'rest'):
            ran[half] = set()
            def record(check, *args, **kwargs):
                ran[half].add(check.name)
                return True
            self.assertEqual(self.check('--local', '--half', half, execute=record,
                                        checks=[dev.Check(k, k) for k in sorted(kinds)]), 0)
            report = self.handoff(code=1)
            self.assertEqual(report['status'], 'partial')
            self.assertEqual(report['elsewhere'], sorted(kinds - ran[half]))
        self.assertEqual(ran['rust'] | ran['rest'], kinds)
        self.assertFalse(ran['rust'] & ran['rest'])
        self.assertEqual(ran['rest'], {'gradle', 'future'})

    def test_empty_half_and_its_partner_are_partial_even_with_all_checks_on_one_side(self):
        for half in ('rust', 'rest'):
            self.assertEqual(self.check('--local', '--half', half), 0)
            self.assertEqual(self.handoff(code=1)['status'], 'partial')

    def test_runner_skips_only_a_completely_empty_plan(self):
        self.assertEqual(self.check('--local', '--half', 'rust'), 0)
        self.assertNotRegex(self.output.getvalue(), r'Nothing to check\.|0 checks selected|No checks selected')
        self.assertEqual(self.check('--local', '--half', 'rust', select=lambda *a, **k: ([], [])), 0)
        self.assertIn('Nothing to check.', self.output.getvalue())

    def test_windows_before_positional_linux_run(self):
        self.pair()
        self.assertEqual(self.handoff('--windows', str(self.windows), str(self.linux))['status'], 'passed')

    def test_two_matching_windows_halves_cover_the_plan(self):
        win = self.pair()
        files = []
        plan = dev.plan
        for half in ('rust', 'rest'):
            with mock.patch.object(dev_handoff, 'sys', platform='win32'):
                self.assertEqual(self.check('--local', '--base', win['scope']['base'], '--half', half,
                                            select=lambda *a, **k: plan(*a, platform='win32', **k)), 0)
            files.append(str(max((self.logs / 'checkout').glob('*/summary.json'))))
        args = [str(self.linux), '--windows']
        self.assertEqual(self.handoff(*args, *reversed(files))['status'], 'passed')
        for bad in (files[:1], files[:1] * 2, files + files[:1]):
            self.handoff(*args, *bad, code=2)
        path = pathlib.Path(files[0])
        data = json.loads(path.read_text())
        for change in (dict(head='other'), dict(status='stale'), dict(finished=False), dict(fingerprint='dirty'),
                       dict(scope=dict(data['scope'], fast=True)), dict(scope=dict(data['scope'], base='other')),
                       dict(scope=dict(data['scope'], paths=[])), dict(scope=dict(data['scope'], incremental=True)),
                       dict(checks=data['checks'][1:]), dict(elsewhere=[]),
                       dict(checks=[dict(c, result='SKIP') for c in data['checks']])):
            with self.subTest(change=change):
                path.write_text(json.dumps(dict(data, **change)))
                self.handoff(*args, *files, code=2)

    def test_windows_covers_its_own_skips_and_preserves_original_results(self):
        windows = self.pair()
        raw = self.linux.read_bytes()
        local = self.handoff(str(self.linux), code=1)
        report = self.handoff(str(self.linux), '--windows', str(self.windows.parent))
        self.assertEqual(report['status'], 'passed')
        combined = self.handoff(str(self.linux), '--windows', str(self.windows), '--compact')
        self.assertEqual(combined['windows']['covered'], report['windows']['covered'])
        self.assertEqual(combined['remaining'], [])
        self.assertIn('windows/host', combined['compile_only'])
        self.assertEqual(report['local_status'], 'partial')
        self.assertEqual(report['remaining'], [])
        self.assertEqual(report['windows']['covered'], ['host-windows', 'interop', 'service', 'release-py-win'])
        self.assertEqual(report['windows']['worktree'], windows['worktree'])
        self.assertEqual(report['windows']['checks'][0]['check_only'], ['integration'])
        self.assertEqual(report['checks'], local['checks'])
        self.assertEqual(self.linux.read_bytes(), raw)
        self.assertEqual(json.loads(self.windows.read_text()), windows)
        with contextlib.redirect_stdout(io.StringIO()) as out:
            self.assertEqual(dev.main(['handoff', str(self.linux), '--windows', str(self.windows)]), 0)
        self.assertIn('partial', out.getvalue())
        self.assertIn('Combined: passed', out.getvalue())

    def test_windows_does_not_clear_a_missing_local_android_sdk(self):
        with mock.patch.object(dev, 'android_sdk_dir', return_value=None):
            self.pair('client/app/build.gradle')
            report = self.handoff(str(self.linux), '--windows', str(self.windows), code=1)
        self.assertEqual(report['remaining'], ['app'])
        self.assertEqual(report['status'], 'partial')
        self.assertIn('app', report['next'])

    def test_only_matching_complete_windows_coverage_counts(self):
        win = self.pair()
        host, *rest = win['checks']
        changes = [dict(head='other'), dict(platform='linux'), dict(fingerprint='different'),
                   dict(paths=[]), dict(status='partial'), dict(finished=False), dict(passed=False),
                   dict(remaining=['host']), dict(elsewhere=['service']), dict(checks=rest),
                   dict(checks=[host, *rest, host])]
        for key, value in [('fast', True), ('local', False), ('paths', win['paths']),
                           ('base', 'other'), ('merge_base', 'other')]:
            changes.append(dict(scope=dict(win['scope'], **{key: value})))
        for key, value in [('coverage', 'compile'), ('features', ['extra']), ('binary', 'one'),
                           ('items', []), ('check_only', []), ('result', 'FAIL'), ('result', 'SKIP')]:
            changes.append(dict(checks=[dict(host, **{key: value}), *rest]))
        for change in changes:
            with self.subTest(field=next(iter(change))):
                self.windows.write_text(json.dumps(dict(win, **change)))
                self.assertFalse(self.handoff(str(self.linux), '--windows', str(self.windows), code=2)['passed'])

    def test_malformed_reports_and_dirty_checkouts_are_not_combined(self):
        win = self.pair()
        duplicate = '{"passed": false, ' + json.dumps(win)[1:]
        for text in ('[', 'null', '{}', duplicate, json.dumps(dict(win, checks=None)), json.dumps(dict(win, scope=None))):
            self.windows.write_text(text)
            self.assertFalse(self.handoff(str(self.linux), '--windows', str(self.windows), code=2)['passed'])
        self.windows.write_text(json.dumps(win))
        local = self.linux.read_bytes()
        self.linux.write_text(json.dumps(dict(json.loads(local), checks=win['checks'])))
        self.assertFalse(self.handoff(str(self.linux), '--windows', str(self.windows), code=2)['passed'])
        self.linux.write_bytes(local)
        self.file.write_bytes(b'changed again')
        self.assertFalse(self.handoff(str(self.linux), '--windows', str(self.windows), code=2)['passed'])

    def macos_summary(self, linux_data, checks=None, **overrides):
        if checks is None:
            names = dev_handoff.required_macos_checks(linux_data['paths'])
            checks = [dict(name=n, result='PASS', time='12 s') for n in names]
        data = dict(
            head=linux_data['head'],
            fingerprint=linux_data['fingerprint'],
            worktree='/Users/dev/scratch/slot-1',
            platform='darwin',
            scope=dict(
                paths=None,
                base=linux_data['scope']['merge_base'],
                merge_base=linux_data['scope']['merge_base'],
                expect_head=linux_data['head'],
                local=True,
                fast=False,
            ),
            paths=list(linux_data['paths']),
            checks=checks,
            finished=True,
            passed=True,
            status='passed',
            elapsed_seconds=42.5,
        )
        data.update(overrides)
        return data

    def test_macos_path_filters_stay_in_sync_with_apple_workflows(self):
        import yaml
        repo_root = pathlib.Path(__file__).resolve().parents[1]
        for wf_name, expected in (
            ('nightjar-macos.yml', dev_handoff.MACOS_PATHS),
            ('nightjar-ios.yml', dev_handoff.IOS_PATHS),
        ):
            wf = yaml.safe_load((repo_root / '.github/workflows' / wf_name).read_text(encoding='utf-8'))
            on = wf.get('on', wf.get(True))
            self.assertEqual(tuple(on['push']['paths']), expected, wf_name)

    def test_required_macos_checks_selects_matching_apple_suites(self):
        self.assertEqual(dev_handoff.required_macos_checks(['rust/host/src/main.rs']), [])
        self.assertEqual(
            dev_handoff.required_macos_checks(['client/packaging/homebrew/Casks/nightjar.rb.in']),
            ['macos-desktop', 'macos-universal'],
        )
        self.assertEqual(
            dev_handoff.required_macos_checks(['client/protocol/desktop-ui/src/lib.rs']),
            ['macos-desktop', 'macos-universal', 'ios-device', 'ios-simulator', 'tvos'],
        )

    def test_handoff_combines_windows_and_macos_single_or_split_summaries(self):
        self.pair('client/scripts/ios-simulator-verify.sh')
        linux_data = json.loads(self.linux.read_text())
        mac_all = self.root.parent / 'macos.json'
        mac_all.write_text(json.dumps(self.macos_summary(linux_data)))
        report = self.handoff(str(self.linux), '--windows', str(self.windows), '--macos', str(mac_all))
        self.assertEqual(report['status'], 'passed')
        self.assertEqual(report['macos']['covered'], list(dev_handoff.MACOS_CHECKS))
        compact = self.handoff(str(self.linux), '--windows', str(self.windows), '--macos', str(mac_all), '--compact')
        self.assertEqual(compact['macos']['covered'], list(dev_handoff.MACOS_CHECKS))
        # Also verify merging split macOS runs (desktop/universal + ios + tvos) and trailing Linux positional run.
        mac_a = self.root.parent / 'mac-desk.json'
        mac_b = self.root.parent / 'mac-ios.json'
        mac_c = self.root.parent / 'mac-tvos.json'
        mac_a.write_text(json.dumps(self.macos_summary(linux_data, [
            dict(name='macos-desktop', result='PASS', time='10 s'),
            dict(name='macos-universal', result='PASS', time='20 s'),
        ])))
        mac_b.write_text(json.dumps(self.macos_summary(linux_data, [
            dict(name='ios-device', result='PASS', time='15 s'),
            dict(name='ios-simulator', result='PASS', time='12 s'),
        ])))
        mac_c.write_text(json.dumps(self.macos_summary(linux_data, [
            dict(name='tvos', result='PASS', time='18 s'),
        ])))
        merged = self.handoff('--windows', str(self.windows), '--macos', str(mac_a), str(mac_b), str(mac_c), str(self.linux))
        self.assertEqual(merged['status'], 'passed')
        self.assertEqual(merged['macos']['covered'], list(dev_handoff.MACOS_CHECKS))
        with contextlib.redirect_stdout(io.StringIO()) as out:
            self.assertEqual(dev.main(['handoff', str(self.linux), '--windows', str(self.windows), '--macos', str(mac_all)]), 0)
        self.assertIn('macOS report:', out.getvalue())
        self.assertIn('Apple checks covered on macOS:', out.getvalue())
        # macOS alone never clears open Windows skips.
        partial = self.handoff(str(self.linux), '--macos', str(mac_all), code=1)
        self.assertEqual(partial['status'], 'partial')
        self.assertIn('host-windows', partial['remaining'])

    def test_handoff_accepts_macos_alone_when_no_windows_skips_exist(self):
        (self.root / 'Cargo.toml').write_text('[workspace]\nmembers=[]\n')
        cfg = self.root / '.config/nextest.toml'
        cfg.parent.mkdir(parents=True, exist_ok=True)
        cfg.write_text('[profile.ci]\n')
        (self.root / 'tools').mkdir(exist_ok=True)
        (self.root / 'tools/test_dev.py').write_text('# stub\n')
        self.commit()
        cfg.write_text('[profile.ci]\nretries = 0\n')
        self.commit()
        plan = dev.plan
        with mock.patch.object(dev_handoff, 'sys', platform='linux'):
            self.assertEqual(self.check('--local', '--base', 'HEAD^',
                                        select=lambda *a, **k: plan(*a, platform='linux', **k)), 0)
        linux = max((self.logs / 'checkout').glob('*/summary.json'))
        linux_data = json.loads(linux.read_text())
        mac = self.root.parent / 'mac-cfg.json'
        mac.write_text(json.dumps(self.macos_summary(linux_data)))
        with mock.patch.object(dev, 'plan', side_effect=lambda *a, **k: plan(*a, **k)):
            report = self.handoff('--macos', str(mac), str(linux))
        self.assertEqual(report['status'], 'passed')
        self.assertEqual(report['macos']['covered'], ['macos-desktop', 'macos-universal'])

    def test_trailing_non_dict_json_returns_unavailable_without_crashing(self):
        self.pair('client/scripts/ios-simulator-verify.sh')
        linux_data = json.loads(self.linux.read_text())
        mac = self.root.parent / 'mac-ok.json'
        mac.write_text(json.dumps(self.macos_summary(linux_data)))
        non_dict = self.root.parent / 'array.json'
        for raw in ('[]', 'null', '123'):
            non_dict.write_text(raw)
            self.assertEqual(self.handoff('--macos', str(mac), str(non_dict), code=2)['status'], 'unavailable')
            self.assertEqual(self.handoff('--windows', str(self.windows), str(non_dict), code=2)['status'], 'unavailable')

    def test_macos_rejects_missing_tampered_or_failing_summaries(self):
        self.pair('client/scripts/ios-simulator-verify.sh')
        linux_data = json.loads(self.linux.read_text())
        valid = self.macos_summary(linux_data)
        mac = self.root.parent / 'mac-bad.json'
        bad_cases = [
            dict(platform='linux'),
            dict(head='0' * 40),
            dict(fingerprint='dirty'),
            dict(paths=[]),
            dict(finished=False),
            dict(passed=False),
            dict(status='partial'),
            dict(elapsed_seconds=True),
            dict(elapsed_seconds=-1),
            dict(worktree=''),
            dict(windows={}),
            dict(scope=dict(valid['scope'], fast=True)),
            dict(scope=dict(valid['scope'], local=False)),
            dict(scope=dict(valid['scope'], paths=['client/scripts/ios-simulator-verify.sh'])),
            dict(scope=dict(valid['scope'], base='other')),
            dict(scope=dict(valid['scope'], merge_base='other')),
            dict(checks=valid['checks'][:-1]),  # missing tvos
            dict(checks=[*valid['checks'][:-1], dict(name='tvos', result='SKIP', time='0 s')]),
            dict(checks=[*valid['checks'][:-1], dict(name='tvos', result='FAIL', time='1 s')]),
            dict(checks=[*valid['checks'], dict(name='unknown-check', result='PASS', time='1 s')]),
            dict(checks=[valid['checks'][0], valid['checks'][0], *valid['checks'][1:]]),
        ]
        for change in bad_cases:
            with self.subTest(change=change):
                mac.write_text(json.dumps(dict(valid, **change)))
                self.assertEqual(
                    self.handoff(str(self.linux), '--windows', str(self.windows), '--macos', str(mac), code=2)['status'],
                    'unavailable',
                )
