"""Save progress during dev checks and show the next step for this checkout."""
import argparse, datetime, hashlib, json, os, pathlib, stat, sys, threading, time

import dev


def snapshot(root, explicit=None, run=None):
    """HEAD identifies committed files. Hash dirty file contents, even for a focused run."""
    head, dirty = dev.changed('HEAD', root)
    # Directories expand to tracked and unignored files. A named file can be ignored.
    if explicit:
        dirty.extend(dev.explicit_paths([p for p in explicit if not (root / dev.posix(p)).is_dir()], root))
    digest = hashlib.sha256()
    for name in sorted(set(dirty)):
        path = root / name
        if run and path.is_relative_to(run):
            continue  # --log-dir may be inside the checkout
        try:
            mode = path.lstat().st_mode
            if stat.S_ISLNK(mode):
                value = os.readlink(path)
            elif stat.S_ISREG(mode):
                with path.open('rb') as f:
                    value = hashlib.file_digest(f, 'sha256').hexdigest()
            else:
                return head, None  # e.g. a dirty submodule
        except FileNotFoundError:
            mode, value = 0, ''
        except OSError:
            return head, None
        digest.update(json.dumps([name, mode, value]).encode())
    return head, digest.hexdigest()


def coverage(check, fast):
    """The scope of a check. Only PASS means the whole scope succeeded."""
    if check.kind in ('host', 'client', 'service', 'interop'):
        return 'compile' if fast else 'test'
    if check.kind in ('python', 'tools', 'client_scripts', 'decky', 'gradle') or (check.kind == 'web' and not fast):
        return 'test'
    return 'static'


def selection(check, fast):
    return dict(name=check.name, kind=check.kind, items=check.items, check_only=check.check_only,
                coverage=coverage(check, fast), binary=check.binary, features=check.features)


def verdict(data):
    if data['status'] == 'stale':
        return 'stale', 'The checkout or its base changed. Rerun checks on the current diff.'
    if not data['finished']:
        return 'incomplete', 'Check whether the run is still active. If interrupted, rerun it.'
    for check in data['checks']:
        if check['result'] == 'FAIL':
            return 'failed', f"Inspect {check['name']}.log and fix the failing check."
    if not data['fingerprint']:
        return 'unverified', 'Cannot fingerprint all dirty files. Verify in a clean checkout before reusing results.'
    if data['remaining']:
        return 'partial', 'Verify skipped or outstanding checks: ' + ', '.join(data['remaining'])
    if data['scope']['paths'] is not None or data['scope']['fast']:
        return 'passed', 'Run the combined diff with python3 tools/dev.py check --local.'
    return 'passed', 'Review the selected coverage before moving to the next build stage.'


class Report:
    """One atomic summary per invocation. A killed process leaves an unfinished run."""
    def __init__(self, root, run, before, checks, paths, unchecked, args, merge_base):
        self.root, self.run = root, run.resolve()
        self.lock = threading.Lock()
        self.started = time.monotonic()
        head, fingerprint = before
        self.data = dict(
            head=head, fingerprint=fingerprint, worktree=str(root), platform=sys.platform,
            started_at=datetime.datetime.now(datetime.timezone.utc).isoformat(),
            scope=dict(paths=args.paths, base=args.base if args.paths is None else None,
                       merge_base=merge_base, local=args.local, fast=args.fast),
            paths=paths, unchecked=unchecked, elsewhere=sorted(set(args.elsewhere)),
            targets={}, finished=False, status='incomplete',
            checks=[dict(selection(c, args.fast), result='PENDING', time='', wait='', detail='') for c in checks])

    def _row(self, idx, row):
        _, result, took, wait, detail = row
        self.data['checks'][idx].update(result=result, time=took, wait=wait, detail=detail)

    def start(self, rows):
        for i, row in enumerate(rows):
            if row:
                self._row(i, row)
        self._save()

    def record(self, idx, row):
        with self.lock:
            self._row(idx, row)
            self._save()

    def finish(self, rows, targets):
        for i, row in enumerate(rows):
            self._row(i, row)
        self.data.update(finished=True, targets=targets)
        if self.data['fingerprint'] and not current(self.data, self.root, self.run):
            self.data['status'] = 'stale'
        self._save()

    def _save(self):
        data = self.data
        data['elapsed_seconds'] = round(time.monotonic() - self.started, 2)
        data['remaining'] = [c['name'] for c in data['checks'] if c['result'] != 'PASS']
        data['status'], data['next'] = verdict(data)
        # Keep the existing meaning of passed for a completed run with skips.
        data['passed'] = data['status'] in ('passed', 'partial')
        tmp = self.run / 'summary.tmp'
        tmp.write_text(json.dumps(data, indent=2) + '\n', encoding='utf-8')
        # A simultaneous reader on Windows can briefly prevent replacement.
        for attempt in range(4):
            try:
                tmp.replace(self.run / 'summary.json')
                break
            except PermissionError:
                if attempt == 3 or os.name != 'nt':
                    raise
                time.sleep(0.05)


def current(data, root, run):
    if data['worktree'] != str(root):
        return False
    try:
        scope = data['scope']
        if snapshot(root, scope['paths'], run) != (data['head'], data['fingerprint']):
            return False
        return scope['base'] is None or dev.git(
            'merge-base', 'HEAD', scope['base'], root=root).strip() == scope['merge_base']
    except SystemExit:  # dev.git raises this when e.g. a temporary base branch is gone.
        return False


def unique_fields(pairs):
    fields = dict(pairs)
    if len(fields) != len(pairs):
        raise ValueError('Duplicate field in check summary.')
    return fields


def check_plan(data, root, platform, head, base, paths):
    """Recreate the whole local selection, including compile-only dependants."""
    scope = data['scope']
    if (data['platform'] != platform or data['head'] != head or scope['merge_base'] != base
            or data['paths'] != paths or data['fingerprint'] != hashlib.sha256().hexdigest()):
        raise ValueError(f'{platform} needs the same clean commit, merge base and changed paths.')
    if (data['finished'] is not True or data['passed'] is not True or data['elsewhere'] != []
            or scope['local'] is not True or scope['fast'] is not False or scope['paths'] is not None
            or not isinstance(data['worktree'], str) or not data['worktree'] or 'windows' in data
            or type(data['elapsed_seconds']) not in (int, float) or not 0 <= data['elapsed_seconds'] < float('inf')):
        raise ValueError(f'Need a completed {platform} check --local without --paths, --fast or --elsewhere.')
    checks, unchecked = dev.plan(paths, root, local=True, platform=platform)
    skipped = [c.name for c in checks if c.skip]
    if (not checks or data['unchecked'] != unchecked or len(data['checks']) != len(checks)
            or data['remaining'] != skipped or data['status'] != ('partial' if skipped else 'passed')
            or (platform == 'win32' and skipped)):
        raise ValueError(f'Incomplete or mismatched {platform} check list.')
    for row, check in zip(data['checks'], checks):
        expected = dict(selection(check, False), result='SKIP' if check.skip else 'PASS', detail=check.describe())
        if not isinstance(row['time'], str) or any(row[key] != value for key, value in expected.items()):
            raise ValueError(f'Unexpected {platform} coverage or result for {check.name}.')
    return checks


def combine(local, root, path):
    """Compare a trusted copy supplied by the user. Nothing here authenticates a remote result."""
    if path.is_dir():
        path /= 'summary.json'
    windows = json.loads(path.read_text(encoding='utf-8-sig'), object_pairs_hook=unique_fields)
    ref = local['scope']['base']
    if local['worktree'] != str(root) or not isinstance(ref, str) or not ref or ref.startswith('-'):
        raise ValueError('Need a local diff check from this checkout.')
    base, paths = dev.changed(ref, root)
    # The laptop can receive the resolved base instead of the local tracking ref.
    if windows['scope']['base'] not in (ref, base):
        raise ValueError('Windows check used a different base.')
    checks = check_plan(local, root, 'linux', local['head'], base, paths)
    remote = check_plan(windows, root, 'win32', local['head'], base, paths)
    # Recheck after planning. No log directory is exempt from the clean-tree check.
    if not current(local, root, None):
        raise ValueError('Combining summaries requires a current, clean checkout.')
    suites = {c.name: set(c.items + c.check_only) for c in remote}
    names = {'host-windows': 'host', 'release-py-win': 'release-py', 'interop': 'interop', 'service': 'service'}
    covered = []
    for check in checks:
        if check.name in names and check.skip.startswith('windows-only:'):
            items = {name.removesuffix(' (Windows half)') for name in check.items}
            if items and items <= suites.get(names[check.name], set()):
                covered.append(check.name)
    remaining = [name for name in local['remaining'] if name not in covered]
    report = dict(local, local_status=local['status'], remaining=remaining, passed=not remaining,
                  windows=dict(windows, summary=str(path.resolve()), covered=covered))
    report['status'], report['next'] = verdict(report)
    return report


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('run', nargs='?', type=pathlib.Path, help='check log directory or summary.json (default: latest here)')
    parser.add_argument('--windows', type=pathlib.Path,
                        help='trusted Windows run directory or summary.json for this clean Linux --local diff')
    parser.add_argument('--json', action='store_true')
    args = parser.parse_args(argv)
    root = dev.ROOT

    def unavailable(reason):
        if args.json:
            print(json.dumps(dict(status='unavailable', passed=False, next=reason)))
        else:
            print(reason, file=sys.stderr)
        return 2

    if args.run:
        files = [args.run / 'summary.json' if args.run.is_dir() else args.run]
    else:
        folder = dev.default_log_root() / dev.worktree_name(root)
        files = sorted(folder.glob('*/summary.json'), reverse=True)
    for path in files:
        try:
            data = json.loads(path.read_text(encoding='utf-8'), object_pairs_hook=unique_fields if args.windows else None)
        except (OSError, ValueError, RecursionError) as e:
            return unavailable(f'Cannot read {path}: {e}')
        if not isinstance(data, dict):
            return unavailable(f'Invalid check summary in {path}.')
        if args.run or data.get('worktree') == str(root):
            break
    else:
        return unavailable('No check summary for this worktree. Run python3 tools/dev.py check --local.')
    if 'fingerprint' not in data:
        return unavailable('This summary predates content checks. Rerun the check.')
    if args.windows:
        try:
            data = combine(data, root, args.windows)
        except (OSError, ValueError, KeyError, TypeError, RecursionError, SystemExit) as e:
            return unavailable(f'Cannot combine checks: {e}')
    elif not current(data, root, path.resolve().parent):
        data.update(status='stale', passed=False)
        data['status'], data['next'] = verdict(data)
    if args.json:
        print(json.dumps(dict(data, log_dir=str(path.resolve().parent)), indent=2))
    else:
        scope = data['scope']
        mode = 'fast' if scope['fast'] else 'local' if scope['local'] else 'full'
        source = 'explicit paths' if scope['paths'] is not None else f"diff against {scope['base']}"
        took = f"{data['elapsed_seconds']} s" if data['finished'] else f"started {data['started_at'][:19]} UTC"
        local_status = data['local_status'] if args.windows else data['status']
        print(f"{data['head'][:10]}  {data['platform']}  {mode} ({source})  {took}  {local_status}")
        for check in data['checks']:
            extra = f" (+{len(check['check_only'])} compile only)" if check['check_only'] else ''
            if check['result'] == 'SKIP':
                extra = ' ' + check['detail'][:120]
            print(f"  {check['name']:<16} {check['result']:<7} {check['coverage']:<7} {check['time']:>6}{extra}")
        if args.windows:
            print(f"Windows report: {data['windows']['summary']}")
            print("Local skips covered by Windows: " + (', '.join(data['windows']['covered']) or 'none'))
            print(f"Combined: {data['status']}")
        print(f"Logs: {path.parent}\nNext: {data['next']}")
    return 0 if data['status'] == 'passed' else 1
