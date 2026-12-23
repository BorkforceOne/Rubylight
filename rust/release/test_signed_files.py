import contextlib, hashlib, io, json, os, pathlib, re, subprocess, tempfile, types, unittest, zipfile
from unittest.mock import patch
import signed_files as sf

ROOT = pathlib.Path(__file__).resolve().parents[2]
BUILD, SIGNED, TEST = 100, 200, 300
COMMIT, VERSION = 'c' * 40, '9.9.9'


def made(workflow, event='workflow_dispatch', **other):
    return {'path': f'.github/workflows/{workflow}', 'event': event, 'branch': 'main', 'conclusion': 'success',
            'own': True, 'sha': COMMIT, **other}


def digest(content):
    return hashlib.sha256(content).hexdigest()


def package(version=VERSION, body=b'signed'):
    files = {f'rubylight-{version}-windows-x64.zip': b'zip ' + body, f'rubylight-setup-{version}.exe': b'setup ' + body}
    return {**files, 'SHA256SUMS': ''.join(f'{digest(content)}  {name}\n' for name, content in files.items()).encode()}


class GitHub:
    """What GitHub answers: a build, its signed files and their test, all fitting until a test changes them."""

    def __init__(self):
        self.runs = {BUILD: made('rust-windows.yml', 'push'), SIGNED: made('signing-check.yml'), TEST: made('driver-update.yml')}
        self.jobs = {TEST: dict.fromkeys(['find', *sf.PARTS], 'success')}
        self.artifacts, self.packed = [], {}
        self.sums = self.keep(SIGNED, package())
        self.trace(TEST, self.sums)

    def add(self, name, run, content=b'', **other):
        number = len(self.artifacts) + 1
        self.packed[number] = content
        self.artifacts.append((name, {'id': number, 'expired': False, 'digest': 'sha256:' + digest(content), 'run': run, **other}))

    def keep(self, run, files, **other):
        packed = io.BytesIO()
        with zipfile.ZipFile(packed, 'w') as out:
            for name, content in files.items():
                out.writestr(name, content)
        self.add(f'signed-files-before-release-{BUILD}', run, packed.getvalue(), **other)
        return digest(files['SHA256SUMS'])

    def trace(self, run, sums):
        self.add(f'tested-signed-files-{sums}', run)

    def replace(self, files, **other):
        """Other kept files, which the driver update test has passed as they are."""
        self.artifacts.clear()
        self.trace(TEST, self.keep(SIGNED, files, **other))

    def api(self, path, pick):
        if found := re.fullmatch(r'actions/runs/(\d+)', path):
            return [self.runs[int(found[1])]]
        if found := re.fullmatch(r'actions/runs/(\d+)/jobs', path):
            return [{'name': name, 'conclusion': ended} for name, ended in self.jobs[int(found[1])].items()]
        name = re.fullmatch(r'actions/artifacts\?name=(.+)', path)[1]
        return [artifact for called, artifact in self.artifacts if called == name]

    def run(self, command, stdout, **options):
        number = re.fullmatch(r'repos/[^/]+/[^/]+/actions/artifacts/(\d+)/zip', command[2])[1]
        stdout.write(self.packed[int(number)])


class Take(unittest.TestCase):
    def setUp(self):
        self.github = GitHub()

    def take(self):
        with (tempfile.TemporaryDirectory() as folder, patch.object(sf, 'api', self.github.api),
              patch.object(sf, 'subprocess', types.SimpleNamespace(run=self.github.run)),
              contextlib.redirect_stdout(io.StringIO()) as said, contextlib.redirect_stderr(said)):
            out = pathlib.Path(folder) / 'signed'
            code = sf.main(['take', '--build', str(BUILD), '--commit', COMMIT, '--version', VERSION, '--out', str(out)])
            taken = {path.name: path.read_bytes() for path in out.iterdir()} if out.exists() else {}
        return code, said.getvalue(), taken

    def refuses(self, why):
        code, said, taken = self.take()
        self.assertEqual((code, taken), (1, {}), said)
        self.assertRegex(said, r'(?m)^::error::.*' + why)

    def test_files_that_fit_are_taken_as_they_are(self):
        code, said, taken = self.take()
        self.assertEqual((code, taken), (0, package()), said)
        self.assertIn(f'signed by Signing check {SIGNED}, tested by Driver update test {TEST}, SHA256SUMS {self.github.sums}', said)

    def test_the_build_must_be_mains_green_one_of_this_commit(self):
        for change, why in (({'sha': 'd' * 40}, f'built {"d" * 40}, not {COMMIT}'), ({'conclusion': 'failure'}, 'conclusion is failure'),
                            ({'event': 'pull_request'}, 'event is pull_request'), ({'branch': 'wip/x'}, 'branch is wip/x'),
                            ({'path': '.github/workflows/other.yml'}, 'path is')):
            with self.subTest(change):
                self.github = GitHub()
                self.github.runs[BUILD].update(change)
                self.refuses(why)

    def test_only_a_green_signing_check_of_main_counts(self):
        for change in ({'conclusion': 'failure'}, {'conclusion': None}, {'branch': 'x'}, {'own': False}, {'event': 'pull_request'},
                       {'path': '.github/workflows/driver-update.yml'}):
            with self.subTest(change):
                self.github = GitHub()
                self.github.runs[SIGNED].update(change)
                self.refuses(f'run {SIGNED} is no green signing-check.yml run of main: {next(iter(change))} is')

    def test_files_of_another_build_or_none_are_not_taken(self):
        for name in ('signed-files-before-release-101', 'not-a-release-signed-test-files', None):
            with self.subTest(name):
                self.github = GitHub()
                kept = self.github.artifacts.pop(0)
                if name:
                    self.github.artifacts.append((name, kept[1]))
                self.refuses(f'no Signing check has kept signed files of build {BUILD}')

    def test_expired_files_and_a_broken_download_are_not_taken(self):
        self.github.artifacts[0][1]['expired'] = True
        self.refuses('its files are no longer kept')
        self.github = GitHub()
        self.github.packed[1] += b'x'
        self.refuses('the download is not what GitHub keeps')

    def test_the_files_must_be_what_their_checksums_say(self):
        zip_name, setup = f'rubylight-{VERSION}-windows-x64.zip', f'rubylight-setup-{VERSION}.exe'
        good = package()
        for files, why in (({**good, setup: b'other'}, f'{setup} is not what SHA256SUMS says'),
                           ({**good, zip_name: b'other'}, f'{zip_name} is not what SHA256SUMS says'),
                           ({**good, 'more.exe': b''}, 'found .*more.exe'),
                           ({name: good[name] for name in (setup, 'SHA256SUMS')}, 'expected rubylight-'),
                           ({**good, 'SHA256SUMS': good['SHA256SUMS'] + b'0  more.exe\n'}, 'lists other files too'),
                           (package('9.9.8'), f'expected one setup of {VERSION}')):
            with self.subTest(why):
                self.github = GitHub()
                self.github.replace(files)
                self.refuses(why)

    def test_a_green_driver_update_test_of_exactly_these_files_is_needed(self):
        none = f'no green Driver update test of exactly these files .*Run it on main with signed_run {SIGNED}'
        self.github.artifacts.pop()
        self.refuses(none)
        self.github.trace(TEST, 'f' * 64)
        self.refuses(none)
        for change in ({'conclusion': 'failure'}, {'own': False}, {'branch': 'x'}, {'path': '.github/workflows/rust-windows.yml'}):
            with self.subTest(change):
                self.github = GitHub()
                self.github.runs[TEST].update(change)
                self.refuses(f'run {TEST} is no green driver-update.yml run of main')
        for part in sorted(sf.PARTS):
            for ended in ('failure', 'skipped', None):
                with self.subTest(part=part, ended=ended):
                    self.github = GitHub()
                    self.github.jobs[TEST][part] = ended
                    self.refuses(f'run {TEST} did not pass {part}')
                    del self.github.jobs[TEST][part]
                    self.refuses(f'run {TEST} did not pass {part}')

    def test_a_second_test_or_signing_that_does_not_fit_is_passed_over(self):
        self.github.runs[301] = made('driver-update.yml', conclusion='failure')
        self.github.artifacts.insert(0, self.github.artifacts.pop())
        self.github.trace(301, self.github.sums)
        self.github.runs[201] = made('signing-check.yml')
        self.github.keep(201, package(body=b'untested'))
        code, said, taken = self.take()
        self.assertEqual((code, taken), (0, package()), said)
        self.assertIn('Signing check 201: no green Driver update test', said)

    def test_two_tested_signings_of_one_build_are_for_a_person_to_decide(self):
        self.github.runs[201] = made('signing-check.yml')
        self.github.trace(TEST, self.github.keep(201, package(body=b'again')))
        self.refuses(f'Signing checks {SIGNED} and 201 both kept tested files')


class Sums(unittest.TestCase):
    def test_a_test_machine_gets_the_files_the_test_names(self):
        with tempfile.TemporaryDirectory() as folder:
            for name, content in package().items():
                (pathlib.Path(folder) / name).write_bytes(content)
            expected = digest(package()['SHA256SUMS'])
            for arguments, code, text in (([], 0, expected), (['--expect', expected], 0, expected),
                                          (['--expect', 'f' * 64], 1, 'other signed files than expected'),
                                          (['--expect', ''], 1, 'other signed files than expected')):
                with self.subTest(arguments), contextlib.redirect_stdout(io.StringIO()) as said, contextlib.redirect_stderr(said):
                    self.assertEqual(sf.main(['sums', folder, *arguments]), code)
                self.assertIn(text, said.getvalue())

    def test_the_workflows_use_the_names_this_looks_for(self):
        text = {name: (ROOT / f'.github/workflows/{name}.yml').read_text(encoding='utf-8') for name in ('signing-check', 'driver-update')}
        self.assertIn(f'          name: {sf.KEPT}${{{{ env.BUILD }}}}\n', text['signing-check'])
        self.assertIn('          "BUILD=$run" >> $env:GITHUB_ENV\n', text['signing-check'])
        self.assertIn(f'          name: {sf.TESTED}${{{{ needs.find.outputs.sums }}}}\n', text['driver-update'])
        self.assertIn(f'select(startswith("{sf.KEPT}"))', text['driver-update'])
        self.assertIn('signed_files.py sums candidate --expect $env:SUMS\n', text['driver-update'])
        for flow in text.values():
            self.assertNotIn('not-a-release', flow)


if __name__ == '__main__':
    unittest.main()
