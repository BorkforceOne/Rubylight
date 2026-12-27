"""Simulate agent notifications, Play observations and release handoffs without external services."""
import contextlib, io, json, os, pathlib, sys, tempfile, types, unittest
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import dev, dev_watch, dev_handoff, dev_team, release_prep, release_flow, release_status


class Watch(unittest.TestCase):
    def setUp(self):
        folder = pathlib.Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.enterContext(mock.patch.object(dev.build_lock, 'lock_directory', return_value=folder))
        self.enterContext(mock.patch.object(dev_watch.time, 'sleep'))

    def observe(self, *args, code=0):
        with contextlib.redirect_stdout(io.StringIO()) as out:
            self.assertEqual(dev.main(['watch', *args, '--json']), code, out.getvalue())
        return [json.loads(line) for line in out.getvalue().splitlines()]

    def test_quiet_until_a_change_then_return_on_blocker_or_completion(self):
        def task(status):
            return dict(tasks=[dict(task='ui', owner='test', status=status, changes='private')])

        with mock.patch.object(dev_team, 'state_path', return_value='batch'), \
                mock.patch.object(dev_team, 'report', side_effect=list(map(task, ['active', 'active', 'blocked',
                                                                                 'done', 'stale', 'active']))):
            events = self.observe('team', 'batch', code=2)
            self.assertEqual([e['changes'] for e in events], [{'ui': 'active'}, {'ui': 'blocked'}])
            self.assertNotIn('private', str(events))
            self.assertEqual(self.observe('team', 'batch')[-1]['exit_code'], 0)
            self.assertEqual(self.observe('team', 'batch', code=2)[0]['changes']['ui'], 'stale')
            self.assertEqual(self.observe('team', 'batch', '--timeout', '0', code=3)[-1]['event'], 'timeout')

    def test_latest_check_is_pinned_and_failure_wakes_before_other_jobs_finish(self):
        run = dict(log_dir=str(dev.ROOT), status='incomplete', next='waiting')
        with mock.patch.object(dev_handoff, 'read_summary', side_effect=[
                run, dict(run, checks=[dict(name='web', result='PENDING')]),
                dict(run, checks=[dict(name='web', result='FAIL')])]) as read:
            events = self.observe('check', code=1)
        self.assertEqual(events[-1]['changes'], {'web': 'FAIL'})
        self.assertEqual(read.call_args.args[1], dev.ROOT)

    def test_release_waits_only_for_observable_state_and_never_approves(self):
        sha = 'b' * 40
        def stages(state):
            return [dict(id='host_build', status=state, next='Check the build'),
                    dict(id='host_tag', status='approval', next='Request approval')]

        args = ['release', '--expect-head', sha, '--no-gh']
        with mock.patch.object(release_prep, 'clean_head', return_value=sha), \
                mock.patch.object(release_status, 'snapshot', return_value={'candidate_sha': sha, 'checks': []}) as snap, \
                mock.patch.object(release_flow, 'plan', side_effect=list(map(stages, ['pending', 'passed', 'passed', 'failed']))):
            self.assertEqual(self.observe(*args, '--stage', 'host_build')[-1]['changes'], {'host_build': 'passed'})
            self.assertTrue(snap.call_args.args[-1])
            self.assertEqual(self.observe(*args, code=2)[0]['action'], 'Request approval')
            self.assertEqual(self.observe(*args, code=1)[0]['action'], 'Check the build')
        with mock.patch.object(release_prep, 'clean_head', return_value=None):
            self.assertEqual(self.observe(*args, code=1)[0]['changes'], {'candidate': 'stale'})

    def test_signed_driver_failure_interrupts_other_observations(self):
        sha = 'a' * 40
        failure = dict(id='signed_driver_update', status='failed', next='Stop and inspect signed files')
        snapshot = dict(candidate_sha=sha, checks=[failure], nightjar_tagged=True)
        with mock.patch.object(release_prep, 'clean_head', return_value=sha), \
                mock.patch.object(release_status, 'snapshot', return_value=snapshot), \
                mock.patch.object(release_flow, 'plan', side_effect=AssertionError):
            event, = self.observe('release', '--expect-head', sha, '--stage', 'nightjar_tag', code=1)
        self.assertEqual(event['changes'], {'signed_driver_update': 'failed'})
        self.assertIn('Stop', event['action'])

    def test_play_observes_exact_bundle_without_edits_or_key_disclosure(self):
        publisher = mock.Mock()
        client = types.ModuleType('googleapiclient.discovery')
        client.build = mock.Mock(return_value=publisher)
        auth = types.ModuleType('google.oauth2')
        auth.service_account = mock.Mock()
        libs = {'google.oauth2': auth, 'googleapiclient.discovery': client}
        states = mock.Mock(STATE_PREFIX='STATE_', STATE_PUBLISHED='STATE_PUBLISHED')
        beta = ('8.0.1', [4], 'STATE_PUBLISHED')
        states.release_states.side_effect = [
            [('8.0.1', [4], 'STATE_IN_REVIEW')], [beta], [beta, beta], [beta],
            [('8.0.1', [4], 'STATE_NOT_APPROVED')], RuntimeError('private-details')]
        with mock.patch.dict(os.environ, PLAY_SERVICE_ACCOUNT_JSON='{}'), mock.patch.dict(sys.modules, libs), \
                mock.patch.object(release_prep, 'load_module', return_value=states):
            events = self.observe('play', '8.0.1', '4')
            self.assertEqual([e['changes']['beta'] for e in events], ['in_review', 'published'])
            self.observe('play', '8.0.1', '4', code=2)
            self.observe('play', '8.0.1', '5', code=2)
            self.observe('play', '8.0.1', '4', code=1)
            events = self.observe('play', '8.0.1', '4', '--track', 'production', code=2)
            self.assertNotIn('private-details', str(events))
            states.release_states.assert_called_with(publisher, 'production')
            publisher.edits.assert_not_called()
        with mock.patch.dict(os.environ, PLAY_SERVICE_ACCOUNT_JSON=''):
            self.observe('play', '8.0.1', '4', code=2)


if __name__ == '__main__':
    unittest.main()
