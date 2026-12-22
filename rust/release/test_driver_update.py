import json, os, pathlib, re, subprocess, sys, tempfile, threading, types, unittest
from unittest.mock import patch
import yaml
import driver_update as du

ROOT = pathlib.Path(__file__).resolve().parents[2]
WORKFLOW = '.github/workflows/driver-update.yml'


def workflow(name):
    return yaml.safe_load((ROOT / name).read_text(encoding='utf-8'))


class Names(unittest.TestCase):
    def test_no_function_hides_another_one_behind_a_name_of_its_own(self):
        # update() runs on GitHub's Windows only: there a hidden name ended all three update parts at once.
        functions = {name: f.__code__ for name, f in vars(du).items() if isinstance(f, types.FunctionType)}
        for name, code in functions.items():
            own = set(code.co_varnames[code.co_argcount:]) | set(code.co_cellvars)
            self.assertEqual(own & functions.keys(), set(), name)


class Reading(unittest.TestCase):
    def test_driver_versions_compare_as_numbers(self):
        self.assertGreater(du.version('8.0.1.8500'), du.version('8.0.1.999'))
        self.assertGreater(du.version('8.0.2.1'), du.version('8.0.1.8500'))
        inf = '[Version]\r\nDriverVer = 12/22/2026,8.0.1.8523\r\n; DriverVer = 01/01/2026,1.0.0.0\r\n'
        for encoding in ('utf-8', 'utf-8-sig', 'utf-16'):
            self.assertEqual(du.inf_version(inf.encode(encoding)), '8.0.1.8523', encoding)

    def test_the_version_is_the_hosts_and_the_publishers_are_the_drivers_own(self):
        lock = '[[package]]\nname = "butterpollo-audio"\nversion = "1.0.0"\n\n[[package]]\nname = "butterpollo"\nversion = "8.0.2"\n'
        self.assertEqual(du.locked_version(lock), '8.0.2')
        self.assertEqual(du.locked_version(lock.replace('\n', '\r\n')), '8.0.2')
        listed = ('Microsoft PnP Utility\n\nPublished Name:     oem9.inf\nOriginal Name:      other.inf\nSigner Name:        Microsoft\n\n'
                  'Published Name:     oem12.inf\nOriginal Name:      rubylight_vgamepad.inf\nSigner Name:        Somebody\n\n'
                  'Published Name:     oem14.inf\nOriginal Name:      rubylight_vdisplay.inf\nSigner Name:        \nAttributes:         Legacy\n')
        self.assertEqual(du.driver_publishers(listed), {'gamepad': {'Somebody'}, 'display': {''}})

    def test_setup_log_problems_are_its_warnings_errors_and_notes(self):
        log = ('[   0.001] Rubylight setup 8.0.1 (unix time 1)\n[   0.410] warning: a device was skipped\n'
               '[  12.000] note: The service name could not be updated\n[  13.250] exit code 3010\n'
               '[  13.251] no warning: here\n')
        self.assertEqual(du.setup_problems(log), ['warning: a device was skipped', 'note: The service name could not be updated'])
        self.assertEqual(du.setup_problems(log, (r'device was skipped', r'^note: The service')), [])
        self.assertEqual(du.restart_reasons(log), ['[  13.250] exit code 3010'])

    def test_host_log_problems_leave_out_what_the_earlier_version_logged_too(self):
        old = '2026-12-22T01:00:00.000001Z  WARN butterpollo_x: sink 4 of 12 is gone\n'
        log = (old + '2026-12-22T02:00:00.000001Z  INFO butterpollo: started\n'
               '2026-12-22T02:00:01.000001Z  WARN butterpollo_x: sink 7 of 9 is gone\n'
               '2026-12-22T02:00:02.000001Z  WARN butterpollo: no graphics adapter yet; streams wait\n'
               '2026-12-22T02:00:03.000001Z ERROR butterpollo_y: driver lost\n  a second line\n')
        known = [line.split(' ', 1)[1] for line in du.host_problems(old, expected=())]
        self.assertEqual(du.host_problems(log, '2026-12-22T01:30:00.000000', known), ['ERROR butterpollo_y: driver lost'])
        self.assertEqual(len(du.host_problems(log)), 3)
        self.assertEqual(du.host_problems(log, levels=('ERROR',)), ['ERROR butterpollo_y: driver lost'])

    def test_leftovers_name_only_what_is_new(self):
        before = {'services': ['a', 'b'], 'files': ['x']}
        after = {'services': ['b', 'ApolloService'], 'files': ['x'], 'tasks': ['t']}
        self.assertEqual(du.leftovers(before, after), ['services: ApolloService', 'tasks: t'])

    def test_the_older_installer_is_a_pinned_one_and_versions_compare_by_release(self):
        self.assertEqual(du.old_version('rubylight-setup-8.0.1.exe'), '8.0.1')
        for name in ('rubylight-setup-8.0.0.exe', 'setup-8.0.1.exe', 'rubylight-setup-8.0.1-rc.39.exe'):
            with self.assertRaises(ValueError, msg=name):
                du.old_version(name)
        for digest in du.OLD.values():
            self.assertRegex(digest, r'^[0-9a-f]{64}$')
        self.assertEqual(len(set(du.OLD.values())), len(du.OLD))
        self.assertTrue(du.newer('8.0.3', '8.0.2'))
        self.assertTrue(du.newer('8.0.3-rc.4', '8.0.2'))
        self.assertTrue(du.newer('8.0.10', '8.0.9'))
        self.assertFalse(du.newer('8.0.2', '8.0.2'))

    def test_half_replaced_files_and_setups_work_folder_are_no_program_files(self):
        half = r'assets\web\.butterpollo-new-77-1700000000000000000'
        aside = '.butterpollo-old-77-1700000000000000001-0'
        files = {'butterpollo.exe': '1', half: '2', aside: '3', r'.staging\transaction-1-2\previous\butterpollo.exe': '4',
                 r'.staging\.butterpollo-new-1-2': '5', '.butterpollo-new-notes.txt': '6'}
        self.assertEqual(sorted(du.program_files(files)), ['.butterpollo-new-notes.txt', 'butterpollo.exe'])
        self.assertEqual(du.half_replaced(files), sorted([aside, half]))
        # The names are the ones the program gives them.
        source = (ROOT / 'rust/core/src/update_files.rs').read_text(encoding='utf-8')
        for name in ('.butterpollo-new-', '.butterpollo-old-'):
            self.assertIn(f'parent.join(format!("{name}{{id}}"))', source)


class Report(unittest.TestCase):
    def test_an_error_fails_its_step_and_only_a_needed_step_stops_the_run(self):
        with tempfile.TemporaryDirectory() as folder, patch.dict(os.environ), patch('builtins.print'), \
                patch('traceback.print_exc'):
            os.environ.pop('GITHUB_STEP_SUMMARY', None)
            report = du.Report(pathlib.Path(folder) / 'evidence')
            self.assertEqual(report.finish(), 1, 'a run that checked nothing')
            report.check('fine', True)
            self.assertEqual(report.finish(), 0)
            with report.step('first'):
                raise ValueError('broken')
            with self.assertRaises(du.Stop), report.step('second', needed=True):
                report.check('a | b', False)
            with report.step('third', needed=True):
                pass
            self.assertEqual([row[:2] for row in report.rows], [('fine', True), ('first', False), ('a | b', False)])
            self.assertEqual(report.finish(), 1)
            self.assertIn(r'a \| b', (report.folder / 'result.md').read_text(encoding='utf-8'))

    def test_a_windows_without_xinput_fails_or_is_listed_as_not_tested(self):
        name = 'Update: XInput shows the controller to games'
        with tempfile.TemporaryDirectory() as folder, patch.dict(os.environ), patch('builtins.print') as said:
            summary = pathlib.Path(folder) / 'summary.md'
            os.environ['GITHUB_STEP_SUMMARY'] = str(summary)
            there, missing = pathlib.Path(folder) / 'xinputhid.inf', pathlib.Path(folder) / 'xinput1_4.dll'
            there.touch()
            for without, files, can, rows, code in (
                    (False, (there, there), True, [], 0),
                    # The option hides nothing once the files are there.
                    (True, (there, there), True, [], 0),
                    (False, (there, missing), False, [(name, False)], 1),
                    (True, (there, missing), False, [(name, None)], 0)):
                report = du.Report(pathlib.Path(folder) / 'evidence')
                test = types.SimpleNamespace(report=report, check=report.check, without_xinput=without)
                with patch.object(du, 'XINPUT_FILES', tuple(map(str, files))):
                    self.assertEqual(du.Test.xinput(test, 'Update'), can)
                self.assertEqual([row[:2] for row in report.rows], rows)
                self.assertTrue(all(str(missing) in row[2] and str(there) not in row[2] for row in report.rows))
                if rows == [(name, None)]:
                    self.assertEqual(report.finish(), 1, 'a run that only left something out')
                    self.assertIn(f'**{name}: NOT TESTED: this Windows lacks {missing}**', summary.read_text(encoding='utf-8'))
                    self.assertIn('| ⚠️ |', (report.folder / 'result.md').read_text(encoding='utf-8'))
                    self.assertTrue(any('::warning::NOT TESTED' in str(call) for call in said.call_args_list))
                report.check('something else', True)
                self.assertEqual(report.finish(), code)

    def test_it_refuses_every_pc_but_a_github_runner(self):
        env = {k: v for k, v in os.environ.items() if k not in ('GITHUB_ACTIONS', 'RUNNER_ENVIRONMENT')}
        for extra in ({}, {'GITHUB_ACTIONS': 'true', 'RUNNER_ENVIRONMENT': 'self-hosted'}):
            done = subprocess.run([sys.executable, str(ROOT / 'rust/release/driver_update.py'), 'fresh', '--candidate', '.'],
                                  env={**env, **extra}, capture_output=True, text=True)
            self.assertEqual(done.returncode, 2, done.stderr)
            self.assertIn('only a GitHub-hosted Windows runner', done.stderr)

    def test_the_part_for_a_real_pc_only_reads_input_and_cannot_leave_xinput_out(self):
        source = (ROOT / 'rust/release/driver_update.py').read_text(encoding='utf-8')
        body = source.split('def input_only(test):')[1].split('\ndef ')[0]
        for word in ('run_setup', 'pnputil', 'as_system', 'StandardUser', 'stand_in'):
            self.assertNotIn(word, body)
        done = subprocess.run([sys.executable, str(ROOT / 'rust/release/driver_update.py'), 'input', '--candidate', '.',
                               '--without-xinput'], capture_output=True, text=True)
        self.assertEqual(done.returncode, 2, done.stderr)
        self.assertIn('XInput is what it is for', done.stderr)


class CutOff(unittest.TestCase):
    """cut_off() against a setup, a taskkill and a service that only move files about."""

    def rows(self, restored=True, setup_fails=False):
        with tempfile.TemporaryDirectory() as folder, patch('builtins.print'), patch('traceback.print_exc'):
            root = pathlib.Path(folder)
            install, profile, killed = root / 'Rubylight', root / 'config', threading.Event()
            profile.mkdir()
            old = {f'file{number}.dll': f'old {number}' for number in range(5)}
            install.mkdir()
            for name, text in old.items():
                (install / name).write_text(text)
            record = lambda phase, **more: (profile / 'update-result.json').write_text(json.dumps({'phase': phase, **more}))

            def as_system(command):
                if setup_fails:
                    return 1
                (install / '.staging').mkdir()
                (install / '.staging' / 'file0.dll').write_text('old 0')
                record('installing', backup='there')
                for number in range(5):
                    if killed.wait(.1):
                        (install / f'.butterpollo-new-7-{number}').write_text('hal')
                        return 1
                    (install / 'next').write_text(f'new {number}')
                    os.replace(install / 'next', install / f'file{number}.dll')
                killed.wait(5)
                return 1

            def run(command, **options):
                self.assertEqual(command[-1], 'setup.exe')
                killed.set()

            def start_service(script):
                self.assertIn('Start-Service', script)
                for name, text in old.items():
                    if restored or name != 'file0.dll':
                        (install / name).write_text(text)
                record('rolled_back', error='it did not finish')

            report = du.Report(root / 'evidence')
            test = types.SimpleNamespace(check=report.check, logs=set, new_logs=lambda label, before: '',
                                         setup=root / 'setup.exe')
            with patch.multiple(du, INSTALL=install, PROFILE=profile, as_system=as_system, run=run, powershell=start_service,
                                service=lambda: 'Stopped', host_version=lambda: '8.0.1', devices=dict):
                du.cut_off(test, '8.0.1', {})
            return {name: passed for name, passed, _ in report.rows}

    def test_it_ends_setup_midway_and_expects_every_old_file_back(self):
        rows = self.rows()
        self.assertEqual(len(rows), 6)
        self.assertTrue(all(rows.values()), rows)
        rows = self.rows(restored=False)
        self.assertEqual([name for name, passed in rows.items() if not passed],
                         ["Cut off: every program file is 8.0.1's again"])

    def test_a_setup_that_ends_before_it_was_cut_off_is_an_error(self):
        with self.assertRaisesRegex(RuntimeError, 'setup ended by itself: exit code 1'):
            self.rows(setup_fails=True)


class Needed(unittest.TestCase):
    def jobs(self, conclusion='success', **parts):
        ended = {part: parts.get('fresh', conclusion) if part == 'fresh' else conclusion for part in du.PARTS}
        return [{'name': 'windows', 'conclusion': 'success'}, {'name': 'driver-update / find', 'conclusion': 'success'},
                *({'name': f'driver-update / {part}', 'conclusion': end} for part, end in sorted(ended.items()))]

    def test_only_every_part_passing_counts_as_tested(self):
        self.assertTrue(du.tested(self.jobs()))
        self.assertFalse(du.tested(self.jobs(fresh='failure')))
        self.assertFalse(du.tested(self.jobs('skipped')))
        self.assertFalse(du.tested(self.jobs()[:-1]), 'one part did not run at all')
        self.assertFalse(du.tested(self.jobs()[:2]))
        # A matrix GitHub skips is one job, under the name it has in the workflow.
        self.assertFalse(du.tested([*self.jobs()[:2], {'name': 'driver-update / ${{ matrix.part }}', 'conclusion': 'skipped'}]))
        self.assertFalse(du.tested([{'name': 'driver-update', 'conclusion': 'skipped'}]))
        # As runs were before it updated from more than one version.
        self.assertFalse(du.tested([{'name': f'driver-update / {part}', 'conclusion': 'success'} for part in ('update', 'fresh')]))

    def answer(self, runs, jobs, changed, code=0):
        def run(command, **options):
            text = ' '.join(command)
            if command[0] == 'git':
                self.assertIn('bbb', command)
                return types.SimpleNamespace(returncode=code, stdout='\n'.join(changed))
            if '/workflows/' in text:
                self.assertIn('select(.event == "push" or .event == "workflow_dispatch")', text)
            rows = runs if '/workflows/' in text else jobs[int(re.search(r'runs/(\d+)/jobs', text)[1])]
            return types.SimpleNamespace(returncode=0, stdout='\n'.join(map(json.dumps, rows)))

        with tempfile.TemporaryDirectory() as folder:
            output = pathlib.Path(folder) / 'output'
            environment = {'GITHUB_REPOSITORY': 'o/r', 'GITHUB_REF_NAME': 'wip/x', 'GITHUB_OUTPUT': str(output)}
            with patch.dict(os.environ, environment), patch.object(du, 'run', run), patch('builtins.print'):
                du.needed()
            return output.read_text(encoding='utf-8').strip()

    def test_a_push_compares_with_the_last_commit_that_passed(self):
        # The newest run skipped the test: changes since the older one that ran it still count.
        runs = [{'id': 2, 'sha': 'ccc'}, {'id': 1, 'sha': 'bbb'}]
        jobs = {2: self.jobs('skipped'), 1: self.jobs()}
        self.assertEqual(self.answer(runs, jobs, ['docs/x.md', 'rust/web/src/a.ts']), 'needed=false')
        self.assertEqual(self.answer(runs, jobs, ['docs/x.md', 'rust/setup/src/main.rs']), 'needed=true')
        self.assertEqual(self.answer(runs, jobs, [], code=128), 'needed=true', 'a base git does not have')
        self.assertEqual(self.answer([], {}, []), 'needed=true')

    def gate(self, runs, jobs, changed):
        def run(command, **options):
            text = ' '.join(command)
            if command[:2] == ['git', 'rev-parse']:
                return types.SimpleNamespace(returncode=0, stdout='aaa\n')
            if command[0] == 'git':
                files = changed[command[-2]]
                return types.SimpleNamespace(returncode=128 if files is None else 0, stdout='\n'.join(files or []))
            if '/workflows/' in text:
                rows = [found for found in runs if 'head_sha=aaa' not in text or found['sha'] == 'aaa']
            else:
                rows = jobs[int(re.search(r'runs/(\d+)/jobs', text)[1])]
            return types.SimpleNamespace(returncode=0, stdout='\n'.join(map(json.dumps, rows)))

        with patch.object(du, 'run', run), patch('builtins.print'):
            return du.passed('aaa')

    def test_a_release_needs_every_part_for_the_same_setup_service_and_drivers(self):
        this, before = {'id': 2, 'sha': 'aaa'}, {'id': 1, 'sha': 'bbb'}
        none = {'aaa': [], 'bbb': ['docs/x.md']}
        self.assertEqual(self.gate([this], {2: self.jobs()}, none), 0)
        self.assertEqual(self.gate([this], {2: self.jobs('skipped')}, none), 1)
        self.assertEqual(self.gate([], {}, none), 1)
        # An earlier commit counts while nothing it covers changed since.
        both = {2: self.jobs('skipped'), 1: self.jobs()}
        self.assertEqual(self.gate([this, before], both, none), 0)
        self.assertEqual(self.gate([this, before], both, {'bbb': ['rust/service/src/main.rs']}), 1)
        self.assertEqual(self.gate([this, before], both, {'bbb': None}), 1, 'a commit git does not have')

    def test_the_watched_files_exist_and_hold_everything_setup_compiles_in(self):
        for path in du.WATCHED:
            self.assertTrue((ROOT / path).exists(), path)
        shared = []
        for folder in ('rust/setup/src', 'rust/service/src'):
            for source in (ROOT / folder).rglob('*.rs'):
                shared += [(source.parent / path).resolve().relative_to(ROOT.resolve()).as_posix() for path in
                           re.findall(r'#\[path = "([^"]+)"\]', source.read_text(encoding='utf-8'))]
        self.assertGreater(len(shared), 10)
        for path in shared:
            self.assertEqual(du.watched([path]), [path])

    def test_a_change_to_a_watched_file_builds_the_package_it_is_tested_with(self):
        # Without the package Rubylight Windows skips the build, and this test with it.
        detect = next(step['run'] for step in workflow('.github/workflows/rust-windows.yml')['jobs']['changes']['steps']
                      if step.get('id') == 'detect')
        globs = re.findall(r"^    '([^']+)',$", detect.split('PACKAGE_GLOBS = (')[1].split('\n)')[0], re.M)
        self.assertGreater(len(globs), 10)
        for path in du.WATCHED:
            covered = any(path.startswith(glob[:-2]) if glob.endswith('/**') else path == glob for glob in globs)
            self.assertTrue(covered, path)


class Workflows(unittest.TestCase):
    def test_it_can_only_read_and_holds_no_secret(self):
        flow = workflow(WORKFLOW)
        read = {'contents': 'read', 'actions': 'read'}
        self.assertEqual(flow['permissions'], read)
        self.assertNotIn('secrets', (ROOT / WORKFLOW).read_text(encoding='utf-8').replace('holds no secrets', ''))
        for job in flow['jobs'].values():
            self.assertNotIn('permissions', job)
        for step in flow['jobs']['test']['steps']:
            if 'GH_TOKEN' in step.get('env', {}):
                self.assertNotIn('driver_update.py', step['run'])
        call = workflow('.github/workflows/rust-windows.yml')['jobs']['driver-update']
        self.assertEqual(call['permissions'], read)
        self.assertEqual(call['uses'], f'./{WORKFLOW}')
        self.assertNotIn('secrets', call)

    def test_it_updates_every_pinned_release_on_a_windows_the_display_driver_supports(self):
        job = workflow(WORKFLOW)['jobs']['test']
        self.assertEqual(job['runs-on'], 'windows-2025')
        self.assertFalse(job['strategy']['fail-fast'])
        parts = {part['part']: part.get('old') for part in job['strategy']['matrix']['include']}
        self.assertEqual(parts, {'fresh': None, **{f'update from {old}': old for old in du.OLD}})
        self.assertEqual(parts.keys(), du.PARTS)
        self.assertEqual(job['name'], '${{ matrix.part }}', 'tested() reads these names')
        runs = '\n'.join(step.get('run', '') for step in job['steps'])
        self.assertIn('gh release download v${{ matrix.old }} ', runs)
        self.assertIn('--old old/rubylight-setup-${{ matrix.old }}.exe', runs)

    def test_the_workflow_lists_xinput_as_not_tested_and_the_release_proves_it(self):
        steps = [step['run'] for step in workflow(WORKFLOW)['jobs']['test']['steps'] if 'driver_update.py' in step.get('run', '')]
        self.assertEqual([step.split()[2] for step in steps], ['update', 'fresh'])
        for step in steps:
            self.assertTrue(step.endswith(' --without-xinput'), step)
        skill = (ROOT / '.agents/skills/release-prep/SKILL.md').read_text(encoding='utf-8')
        self.assertIn('python rust/release/driver_update.py input --candidate candidate', skill)

    def test_a_run_whose_parts_were_skipped_does_not_end_green(self):
        job = workflow(WORKFLOW)['jobs']['result']
        self.assertEqual((job['needs'], job['if']), (['find', 'test'], 'always()'))
        [step] = job['steps']
        for find, needed, test, code in (
                ('success', 'true', 'success', 0),
                ('success', 'false', 'skipped', 0),
                ('success', 'true', 'skipped', 1),
                ('success', 'true', 'cancelled', 1),
                ('success', 'true', 'failure', 1),
                ('success', '', 'skipped', 1),
                ('failure', '', 'skipped', 1),
                ('cancelled', '', 'skipped', 1)):
            with self.subTest(find=find, needed=needed, test=test):
                if os.name == 'nt':
                    self.skipTest('a shell step for Ubuntu')
                done = subprocess.run(['bash', '-e', '-c', step['run']], capture_output=True, text=True,
                                      env={**os.environ, 'FIND': find, 'NEEDED': needed, 'TEST': test})
                self.assertEqual(done.returncode, code, done.stdout)

    def test_the_probe_is_built_for_it_and_never_shipped(self):
        steps = workflow('.github/workflows/rust-windows.yml')['jobs']['windows']['steps']
        [upload] = [s for s in steps if s.get('with', {}).get('name') == 'butterpollo-driver-probe']
        self.assertEqual(upload['if'], "env.SIGNPATH_ENABLED != 'true'")
        [build] = [s for s in steps if s.get('name') == 'Build and package Rust']
        self.assertIn("-DriverProbe:($env:SIGNPATH_ENABLED -ne 'true')", build['run'])
        script = (ROOT / 'rust/build.ps1').read_text(encoding='utf-8')
        self.assertEqual(re.findall(r'.*installed_driver_probe\'.*', script),
                         ["    if ($DriverProbe) { $buildArgs += '--bin', 'installed_driver_probe' }"])


if __name__ == '__main__':
    unittest.main()
