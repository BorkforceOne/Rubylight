"""One local observer per source. Report changes only and return when work can resume."""
import argparse, dataclasses, hashlib, json, math, os, pathlib, re, time

import build_lock, dev, dev_handoff


@dataclasses.dataclass
class Update:
    states: dict
    code: int | None  # None means keep waiting
    action: str = ''


def slot(kind, identity):
    key = hashlib.sha256(str(identity).encode()).hexdigest()
    return build_lock.HandleSlot(build_lock.lock_directory() / 'watch' / f'{kind}-{key}.lock')


def emit(event, states, *, output, action='', code=None):
    if output:
        print(json.dumps(dict(event=event, changes=states, action=action, exit_code=code)), flush=True)
    else:
        changes = ', '.join(f'{name}={value}' for name, value in states.items())
        print('  '.join(part for part in (event, changes, action) if part), flush=True)


def watch(read, interval, timeout, output):
    """Run as a background command. A terminal event always includes the exit code."""
    deadline = time.monotonic() + timeout
    last = {}
    while True:
        current = read()
        changed = {k: v for k, v in current.states.items() if last.get(k) != v}
        changed.update({k: 'removed' for k in last.keys() - current.states.keys()})
        if current.code is not None:
            emit('finished', changed, output=output, action=current.action, code=current.code)
            return current.code
        if changed:
            emit('changed', changed, output=output)
        last = current.states
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            emit('timeout', {}, output=output, action='Still pending. No result assumed.', code=3)
            return 3
        time.sleep(min(interval, remaining))


def team(batch):
    import dev_team
    rows = dev_team.report(batch)['tasks']
    states = {r['task']: r['status'] for r in rows}
    if not rows or any(value not in ('active', 'done') for value in states.values()):
        return Update(states, 2, 'Inspect ownership, blockers and stale handoffs with team show.')
    if 'active' in states.values():
        return Update(states, None)
    return Update(states, 0, 'Builders reported done. Check the combined diff.')


def check(run):
    data = dev_handoff.read_summary(dev.ROOT, run)
    states = {c['name']: c['result'] for c in data['checks']}
    states['run'] = data['status']
    if data['status'] == 'incomplete' and 'FAIL' not in states.values():
        return Update(states, None)
    action = f"{data['next']} Logs: {data['log_dir']}"
    if data['status'] == 'incomplete':
        action = f"A check failed. Inspect {data['log_dir']}."
    return Update(states, 0 if data['status'] == 'passed' else 1, action)


def release(args):
    import release_flow, release_prep as prep, release_status
    if prep.clean_head(dev.ROOT) != args.expect_head:
        return Update({'candidate': 'stale'}, 1, 'Select the original clean release commit.')
    version = prep.read_cargo_version(dev.ROOT)
    manifest = args.manifest or prep.default_manifest_path(version)
    status = release_status.snapshot(dev.ROOT, version, manifest, args.evidence, args.no_gh)
    if status['candidate_sha'] != args.expect_head or prep.clean_head(dev.ROOT) != args.expect_head:
        return Update({'candidate': 'stale'}, 1, 'Candidate changed during observation.')
    rows = release_flow.plan(status)
    # This failure requires immediate cleanup even if another stage is being watched.
    for row in rows:
        if row['id'] == 'signed_driver_update' and row['status'] == 'failed':
            return Update({row['id']: 'failed'}, 1, row['next'])
    if args.stage:
        rows = [r for r in rows if r['id'] == args.stage]
        if not rows:
            raise ValueError('Unknown release stage. Inspect release_prep.py --status --flow.')
    states = {r['id']: r['status'] for r in rows}
    active = [r for r in rows if r['status'] not in ('passed', 'recorded', 'blocked')]
    for row in active:
        if row['status'] in ('expired', 'failed', 'stale'):
            return Update(states, 1, row['next'])
    for row in active:
        if row['status'] != 'pending':
            return Update(states, 2, row['next'])
    if active:
        return Update(states, None)
    if not rows or 'blocked' in states.values():
        return Update(states, 2, 'Resolve prerequisites in release_prep.py --status --flow.')
    return Update(states, 0, 'Observed checks complete. This grants no release approval.')


def play_reader(version, code, track):
    """Use only the Play releases list. An edit, even an empty one, can supersede another edit."""
    import release_prep as prep
    upload = prep.load_module('nightjar_play', dev.ROOT / 'client/scripts/play_upload.py')
    if not os.environ.get('PLAY_SERVICE_ACCOUNT_JSON', '').strip():
        raise ValueError('Play monitoring requires the existing PLAY_SERVICE_ACCOUNT_JSON environment variable.')
    try:
        from google.oauth2 import service_account
        from googleapiclient.discovery import build
        credentials = service_account.Credentials.from_service_account_info(
            json.loads(os.environ['PLAY_SERVICE_ACCOUNT_JSON']),
            scopes=['https://www.googleapis.com/auth/androidpublisher'])
        publisher = build('androidpublisher', 'v3', credentials=credentials, cache_discovery=False)
    except Exception:
        raise ValueError('Cannot initialize Play. Check the publisher libraries and account configuration.') from None

    def read():
        try:
            matches = [(codes, state) for name, codes, state in upload.release_states(publisher, track)
                       if name == version]
        except Exception:
            # API exceptions may contain credentials, request data or arbitrary remote content.
            return Update({track: 'unverified'}, 2, 'Cannot verify Play state. Check access and connectivity.')
        if len(matches) != 1 or matches[0][0] != [code]:
            return Update({track: 'unverified'}, 2, 'Expected one release with the selected version and bundle.')
        state = matches[0][1]
        if state == upload.STATE_PUBLISHED:
            return Update({track: 'published'}, 0, 'Track publication observed. Promotion needs separate approval.')
        if state == upload.STATE_PREFIX + 'IN_REVIEW':
            return Update({track: 'in_review'}, None)
        if state == upload.STATE_PREFIX + 'NOT_APPROVED':
            return Update({track: 'not_approved'}, 1, 'Review feedback in Play Console.')
        return Update({track: 'manual'}, 2, 'Check the release state in Play Console.')
    return read


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    common = argparse.ArgumentParser(add_help=False)
    common.add_argument('--json', action='store_true', help='emit one compact JSON object per event')
    common.add_argument('--timeout', type=float, default=5400, help='maximum wait in seconds, 0 to observe once')
    common.add_argument('--interval', type=float, help='seconds between observations')
    modes = parser.add_subparsers(dest='kind', required=True)
    p = modes.add_parser('team', parents=[common], help='wait for all builders or a blocker')
    p.add_argument('batch')
    p = modes.add_parser('check', parents=[common], help='follow a local check run in this worktree')
    p.add_argument('run', type=pathlib.Path, nargs='?', help='check log directory or summary (default latest here)')
    p = modes.add_parser('release', parents=[common], help='follow a candidate to the next action')
    p.add_argument('--expect-head', required=True, type=str.lower, metavar='SHA')
    p.add_argument('--stage', help='watch just this release flow stage')
    p.add_argument('--manifest', type=pathlib.Path)
    p.add_argument('--evidence', type=pathlib.Path)
    p.add_argument('--no-gh', action='store_true')
    p = modes.add_parser('play', parents=[common], help='observe a Google Play track, never edit it')
    p.add_argument('version')
    p.add_argument('code', type=int, help='exact Android versionCode')
    p.add_argument('--track', choices=('beta', 'production'), default='beta')
    args = parser.parse_args(argv)
    if args.interval is None:
        args.interval = {'play': 600, 'release': 90}.get(args.kind, 5)
    if (not math.isfinite(args.interval) or args.interval <= 0
            or not math.isfinite(args.timeout) or args.timeout < 0):
        parser.error('use a positive interval and a nonnegative timeout in seconds')
    try:
        if args.kind == 'team':
            import dev_team
            identity = dev_team.state_path(args.batch)
            read = lambda: team(args.batch)
        elif args.kind == 'check':
            # Pin the run at startup. A new focused check must never finish this watch.
            summary = dev_handoff.read_summary(dev.ROOT, args.run)
            identity = pathlib.Path(summary['log_dir'])
            read = lambda: check(args.run or identity)
        elif args.kind == 'release':
            if not re.fullmatch('[a-f0-9]{40}', args.expect_head):
                parser.error('provide the full candidate SHA')
            identity = args.expect_head
            read = lambda: release(args)
        else:
            if not re.fullmatch(r'[0-9]+\.[0-9]+\.[0-9]+', args.version) or args.code < 1:
                parser.error('provide a stable release version and a positive versionCode')
            identity = (args.version, args.code, args.track)
        lock = slot(args.kind, identity)
        if not lock.try_take('watch ' + args.kind):
            emit('busy', {}, output=args.json, action='An observer is already running for this source.', code=2)
            return 2
        try:
            if args.kind == 'play':
                read = play_reader(*identity)
            return watch(read, args.interval, args.timeout, args.json)
        finally:
            lock.release()
    except (OSError, KeyError, TypeError, ValueError, RuntimeError) as e:
        emit('unavailable', {}, output=args.json, action=str(e)[:320], code=2)
        return 2
