"""Offline release evidence, including what Actions cannot prove about signed bytes."""
import pathlib
import sys
import threading
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import release_host as host  # noqa: E402

SHA, OTHER, SUMS = 'a' * 40, 'b' * 40, 'c' * 64


def run(number, workflow, event='workflow_dispatch', branch='main', sha=SHA):
    return dict(id=number, head_sha=sha, path=f'.github/workflows/{workflow}.yml', event=event,
                head_branch=branch, head_repository=dict(full_name=host.REPO), status='completed', conclusion='success')


def jobs(number, names, sha=SHA):
    return [dict(name=name, run_id=number, head_sha=sha, conclusion='success') for name in names]


def artifact(number, name):
    return dict(id=100 + number, name=name, workflow_run=dict(id=number, head_sha=SHA), size_in_bytes=100,
                digest='sha256:' + 'd' * 64, expired=False, expires_at='2099-01-01T10:00:00Z')


class HostEvidence(unittest.TestCase):
    def setUp(self):
        self.build = run(1, 'rust-windows', 'push')
        self.wip = run(2, 'rust-windows', 'push', 'wip/test')
        self.sign = run(3, 'signing-check')
        self.driver = run(4, 'driver-update')
        self.data = {
            'actions/workflows/rust-windows.yml/runs': dict(workflow_runs=[self.build, self.wip]),
            'actions/runs/1/jobs': dict(jobs=jobs(1, ['windows', 'checks', 'linux-package', 'installed'])),
            'actions/runs/1/artifacts': dict(artifacts=[artifact(1, 'butterpollo-rust-windows-x64'),
                                                        artifact(1, 'rubylight-linux-x86_64')]),
            'actions/runs/2/jobs': dict(jobs=jobs(2, ['driver-update / ' + p for p in host.driver_update.PARTS])),
            'actions/workflows/signing-check.yml/runs': dict(workflow_runs=[self.sign]),
            'actions/runs/3/artifacts': dict(artifacts=[artifact(3, 'signed-files-before-release-1')]),
            'actions/workflows/driver-update.yml/runs': dict(workflow_runs=[self.driver]),
            'actions/runs/4/jobs': dict(jobs=jobs(4, host.driver_update.PARTS)),
            'actions/runs/4/artifacts': dict(artifacts=[artifact(4, 'tested-signed-files-' + SUMS)]),
        }

    def get(self, repo, path):
        self.assertEqual(repo, host.REPO)
        return self.data[path.split('?')[0]]

    def checks(self):
        result = host.inspect(SHA, '8.1.4', self.get)
        return {row['id']: row for row in result['checks']}

    def test_driver_search_and_signing_overlap_without_extra_reads(self):
        overlap = threading.Barrier(2, timeout=5)
        reads = []

        def get(repo, path):
            endpoint = path.split('?')[0]
            reads.append(endpoint)
            if endpoint in ('actions/runs/2/jobs', 'actions/workflows/signing-check.yml/runs'):
                self.assertIn('actions/runs/1/artifacts', reads)
                overlap.wait()
            return self.get(repo, path)

        result = host.inspect(SHA, '8.1.4', get)
        self.assertCountEqual(reads, self.data)
        self.assertEqual([row['id'] for row in result['checks']],
                         ['host_build', 'driver_update', 'host_signing', 'signed_driver_update'])

    def test_artifact_metadata_cannot_confirm_the_signed_bytes(self):
        rows = self.checks()
        self.assertEqual([r['status'] for r in rows.values()], ['passed', 'passed', 'passed', 'manual'])
        self.assertEqual(rows['host_signing']['artifact_id'], 103)
        check = rows['signed_driver_update']
        self.assertEqual(check['sha256sums'], SUMS)
        self.assertIn(f'signed_files.py take --commit {SHA} --version 8.1.4', check['next'])

    def test_missing_and_failed_runs_and_workflow_identity(self):
        offline = host.inspect(SHA, '8.1.4', lambda *_: None)
        self.assertTrue(all(c['status'] == 'unverified' and c['next'] for c in offline['checks']))
        for key, value in (('head_sha', OTHER), ('event', 'pull_request'), ('head_branch', 'wip/test'),
                           ('head_repository', {'full_name': 'fork/Rubylight'}), ('path', 'another.yml')):
            with self.subTest(key=key):
                original, self.sign[key] = self.sign[key], value
                self.assertEqual(self.checks()['host_signing']['status'], 'missing')
                self.sign[key] = original
        del self.data['actions/workflows/signing-check.yml/runs']  # No signing lookup without a build.
        self.build['status'] = 'in_progress'
        self.assertEqual(self.checks()['host_build']['status'], 'pending')
        self.build.update(status='completed', conclusion='failure')
        self.data['actions/workflows/rust-windows.yml/runs']['workflow_runs'].insert(0, run(5, 'rust-windows'))
        self.data['actions/runs/5/jobs'] = dict(jobs=[])
        self.assertEqual(self.checks()['host_build']['status'], 'failed')

    def test_skipped_or_mismatched_jobs_are_not_passes(self):
        self.data['actions/runs/2/jobs']['jobs'][0]['conclusion'] = 'skipped'
        self.assertEqual(self.checks()['driver_update']['status'], 'manual')
        self.data['actions/runs/4/jobs']['jobs'][0]['head_sha'] = OTHER
        check = self.checks()['signed_driver_update']
        self.assertEqual(check['status'], 'missing')
        self.assertNotIn('sha256sums', check)
        self.data['actions/runs/1/jobs']['jobs'][0]['run_id'] = 7
        self.assertEqual(self.checks()['host_build']['status'], 'missing')

    def test_older_driver_run_needs_a_full_diff_with_identical_watched_inputs(self):
        self.wip['head_sha'] = OTHER
        for job in self.data['actions/runs/2/jobs']['jobs']:
            job['head_sha'] = OTHER
        doc = dict(filename='docs/README.md')
        diff = dict(status='ahead', merge_base_commit=dict(sha=OTHER), files=[doc])
        self.data[f'compare/{OTHER}...{SHA}'] = diff
        self.assertEqual(self.checks()['driver_update']['status'], 'passed')
        for change in (dict(status='diverged'), dict(files=[doc] * 300), dict(files=[dict(filename='rust/setup/a')]),
                       dict(files=[dict(doc, status='renamed', previous_filename='rust/drivers/a')])):
            self.data[f'compare/{OTHER}...{SHA}'] = dict(diff, **change)
            self.assertEqual(self.checks()['driver_update']['status'], 'manual')

    def test_expired_wrong_build_and_duplicate_artifacts(self):
        for number, name, key in [(3, 'host_signing', 'artifact_id'), (4, 'signed_driver_update', 'sha256sums')]:
            items = self.data[f'actions/runs/{number}/artifacts']['artifacts']
            for change, state in ((dict(expired=True), 'expired'), (dict(expires_at='2024-01-01T00:00:00Z'), 'expired'),
                                  (dict(workflow_run=dict(id=number, head_sha=OTHER)), 'stale'),
                                  (dict(name='signed-files-before-release-9'), 'missing')):
                original, items[0] = items[0], dict(items[0], **change)
                check = self.checks()[name]
                self.assertEqual(check['status'], state)
                self.assertNotIn(key, check)
                items[0] = original
            items.append(items[0])
            self.assertEqual(self.checks()[name]['status'], 'unverified')
            items.pop()
        self.data['actions/runs/1/artifacts']['artifacts'][1]['expired'] = True
        self.assertEqual(self.checks()['host_build']['status'], 'expired')
