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


def clean_candidate(root, expected, before):
    # A diff against HEAD can hide a staged change undone only in the working tree.
    head, fingerprint = before
    return head == expected and bool(fingerprint) and not dev.git(
        '--no-optional-locks', 'status', '--porcelain', '--untracked-files=normal',
        '--ignore-submodules=none', root=root)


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
        return 'stale', 'The checkout, base or build inputs changed. Rerun checks on the current diff.'
    if not data['finished']:
        return 'incomplete', 'Check whether the run is still active. If interrupted, rerun it.'
    for check in data['checks']:
        if check['result'] == 'FAIL':
            return 'failed', f"Inspect {check['name']}.log and fix the failing check."
    if not data['fingerprint']:
        return 'unverified', 'Cannot fingerprint all dirty files. Verify in a clean checkout before reusing results.'
    if data['remaining']:
        return 'partial', 'Verify skipped or outstanding checks: ' + ', '.join(data['remaining'])
    if data.get('half'):
        return 'partial', 'Combine both halves of this check.'
    if data['scope']['paths'] is not None or data['scope']['fast']:
        return 'passed', 'Run the combined diff with python3 tools/dev.py check --local.'
    return 'passed', 'Review the selected coverage before moving to the next build stage.'


class Report:
    """One atomic summary per invocation. A killed process leaves an unfinished run."""
    def __init__(self, root, run, before, checks, paths, unchecked, args, merge_base, verify_inputs=None):
        self.root, self.run = root, run.resolve()
        self.verify_inputs = verify_inputs
        self.lock = threading.Lock()
        self.started = time.monotonic()
        head, fingerprint = before
        self.data = dict(
            head=head, fingerprint=fingerprint, worktree=str(root), platform=sys.platform,
            started_at=datetime.datetime.now(datetime.timezone.utc).isoformat(),
            scope=dict(paths=args.paths, base=args.base if args.paths is None else None,
                       merge_base=merge_base, local=args.local, fast=args.fast, incremental=dev.use_incremental(args)),
            paths=paths, unchecked=unchecked, elsewhere=sorted(set(args.elsewhere)),
            targets={}, finished=False, status='incomplete',
            checks=[dict(selection(c, args.fast), result='SKIP' if c.skip else 'PENDING',
                         time='', wait='', detail=c.skip) for c in checks])
        if args.half:
            self.data['half'] = args.half
            self.data['scope'].update(keep_going=args.keep_going,
                                      fresh_dependencies=args.fresh_dependencies)
        if args.expect_head:
            self.data['scope']['expect_head'] = args.expect_head
        if args.reuse:
            self.data['scope']['base_commit'] = args.base_commit
        self._save()

    def record(self, idx, result, took, wait, detail, metrics=None):
        with self.lock:
            self.data['checks'][idx].update(result=result, time=took, wait=wait, detail=detail)
            if metrics:
                self.data['checks'][idx]['metrics'] = metrics
            self._save()

    def web_install(self, idx, fingerprint):
        with self.lock:
            self.data['checks'][idx]['npm_lock'] = fingerprint

    def revalidate(self):
        """Once drift is seen, restoring the checkout cannot rescue this run."""
        with self.lock:
            if self.data['status'] == 'stale':
                return False
            if current(self.data, self.root, self.run) and (not self.verify_inputs or self.verify_inputs(self.data)):
                return True
            self.data['status'] = 'stale'
            self._save()
            return False

    def finish(self, targets):
        valid = self.revalidate()
        for row in self.data['checks']:
            if row['result'] == 'PENDING':
                row.update(result='NOT RUN', detail='earlier check failed' if valid else 'checkout or base changed')
        self.data.update(finished=True, targets=targets)
        self._save()
        return self.data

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


def base_commit(root, ref):
    return dev.git('rev-parse', '--verify', '--end-of-options', f'{ref}^{{commit}}', root=root).strip()


def current(data, root, run):
    if data['worktree'] != str(root):
        return False
    try:
        scope = data['scope']
        now = snapshot(root, scope['paths'], run)
        if now != (data['head'], data['fingerprint']):
            return False
        if scope.get('expect_head') and not clean_candidate(root, scope['expect_head'], now):
            return False
        if 'base_commit' in scope and base_commit(root, scope['base']) != scope['base_commit']:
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


def check_plan(data, root, platform, head, base, paths, half=None):
    """Recreate the whole local selection, including compile-only dependants."""
    scope = data['scope']
    if (data['platform'] != platform or data['head'] != head or scope['merge_base'] != base
            or scope.get('expect_head', head) != head or data['paths'] != paths
            or data['fingerprint'] != hashlib.sha256().hexdigest()):
        raise ValueError(f'{platform} needs the same clean commit, merge base and changed paths.')
    if (data['finished'] is not True or data['passed'] is not True or data.get('half') != half
            or scope['local'] is not True or scope['fast'] is not False or scope['paths'] is not None
            or not isinstance(data['worktree'], str) or not data['worktree'] or 'windows' in data
            or type(data['elapsed_seconds']) not in (int, float) or not 0 <= data['elapsed_seconds'] < float('inf')):
        raise ValueError(f'Need a completed {platform} check --local without --paths, --fast or --elsewhere.')
    checks, unchecked = dev.plan(paths, root, local=True, platform=platform)
    elsewhere = [c.name for c in checks if half and dev.check_half(c) != half]
    skipped = [c.name for c in checks if c.skip or c.name in elsewhere]
    if (data['elsewhere'] != sorted(elsewhere) or not checks or data['unchecked'] != unchecked or len(data['checks']) != len(checks)
            or data['remaining'] != skipped or data['status'] != ('partial' if skipped or half else 'passed')
            or (platform == 'win32' and any(c.skip for c in checks))):
        raise ValueError(f'Incomplete or mismatched {platform} check list.')
    for row, check in zip(data['checks'], checks):
        expected = dict(selection(check, False), result='SKIP' if check.skip else 'PASS', detail=check.describe())
        if check.name in elsewhere:
            expected.update(result='SKIP', detail='made by another run of this commit')
        if not isinstance(row['time'], str) or any(row[key] != value for key, value in expected.items()):
            raise ValueError(f'Unexpected {platform} coverage or result for {check.name}.')
    return checks


WINDOWS_SUITES = {'host-windows': 'host', 'release-py-win': 'release-py', 'interop': 'interop', 'service': 'service'}


def combine(local, root, path):
    """Compare a trusted copy supplied by the user. Nothing here authenticates a remote result."""
    files = [path] if isinstance(path, pathlib.Path) else path
    if len(files) not in (1, 2):
        raise ValueError('Supply one full Windows run or both halves.')
    files = [p / 'summary.json' if p.is_dir() else p for p in files]
    runs = [json.loads(p.read_text(encoding='utf-8-sig'), object_pairs_hook=unique_fields) for p in files]
    windows = runs[0]
    ref = local['scope']['base']
    if local['worktree'] != str(root) or not isinstance(ref, str) or not ref or ref.startswith('-'):
        raise ValueError('Need a local diff check from this checkout.')
    base, paths = dev.changed(ref, root)
    # The laptop can receive the resolved base instead of the local tracking ref.
    if windows['scope']['base'] not in (ref, base):
        raise ValueError('Windows check used a different base.')
    checks = check_plan(local, root, 'linux', local['head'], base, paths)
    if len(runs) == 2:
        if {r.get('half') for r in runs} != {'rust', 'rest'} or runs[0]['scope'] != runs[1]['scope']:
            raise ValueError('Need complementary Windows halves with matching options and base.')
        for run in runs:
            remote = check_plan(run, root, 'win32', local['head'], base, paths, run['half'])
        rows = [a if a['result'] == 'PASS' else b for a, b in zip(*(r['checks'] for r in runs), strict=True)]
        if any(row['result'] != 'PASS' for row in rows):
            raise ValueError('Missing Windows coverage.')
        windows = dict(windows, checks=rows, elsewhere=[], remaining=[], status='passed',
                       elapsed_seconds=max(r['elapsed_seconds'] for r in runs))
        del windows['half']
        windows['status'], windows['next'] = verdict(windows)
    else:
        remote = check_plan(windows, root, 'win32', local['head'], base, paths)
    # Recheck after planning. No log directory is exempt from the clean-tree check.
    if not current(local, root, None):
        raise ValueError('Combining summaries requires a current, clean checkout.')
    suites = {c.name: set(c.items + c.check_only) for c in remote}
    covered = []
    for check in checks:
        if check.name in WINDOWS_SUITES and check.skip.startswith('windows-only:'):
            items = {name.removesuffix(' (Windows half)') for name in check.items}
            if items and items <= suites.get(WINDOWS_SUITES[check.name], set()):
                covered.append(check.name)
    remaining = [name for name in local['remaining'] if name not in covered]
    report = dict(local, local_status=local['status'], remaining=remaining, passed=not remaining,
                  windows=dict(windows, summary=', '.join(str(p.resolve()) for p in files), covered=covered))
    report['status'], report['next'] = verdict(report)
    return report


def read_summary(root, run=None, windows=None):
    """Use the newest run even if a previous run passed. Never infer success from an old log."""
    if run:
        files = [run / 'summary.json' if run.is_dir() else run]
    else:
        folder = dev.default_log_root() / dev.worktree_name(root)
        files = sorted(folder.glob('*/summary.json'), reverse=True)
    for path in files:
        try:
            data = json.loads(path.read_text(encoding='utf-8'), object_pairs_hook=unique_fields)
        except (OSError, ValueError, RecursionError) as e:
            raise ValueError(f'Cannot read {path}: {e}') from e
        if not isinstance(data, dict) or not isinstance(data.get('worktree'), str):
            raise ValueError(f'Invalid check summary in {path}.')
        if run or data.get('worktree') == str(root):
            break
    else:
        raise ValueError('No check summary for this worktree. Run python3 tools/dev.py check --local.')
    if 'fingerprint' not in data:
        raise ValueError('This summary predates content checks. Rerun the check.')
    if windows:
        try:
            data = combine(data, root, windows)
        except (OSError, ValueError, KeyError, TypeError, RecursionError, SystemExit) as e:
            raise ValueError(f'Cannot combine checks: {e}') from e
    elif not current(data, root, path.resolve().parent):
        data.update(status='stale', passed=False)
        data['status'], data['next'] = verdict(data)
    return dict(data, log_dir=str(path.resolve().parent))


def compact(data):
    """Keep the coverage limits and the route to the full logs, omit file and package lists."""
    row = {k: data[k] for k in ('worktree', 'head', 'platform', 'status', 'remaining', 'next', 'log_dir',
                               'elapsed_seconds', 'finished')}
    scope = data['scope']
    if not data['finished']:
        row['started_at'] = data['started_at']
    row['mode'] = 'fast' if scope['fast'] else 'local' if scope['local'] else 'full'
    row['focused'] = scope['paths'] is not None
    row['base'] = scope['base']
    row['path_count'] = len(data['paths'])
    row['unchecked_count'] = len(data['unchecked'])
    row['checks'] = {c['name']: c['result'] for c in data['checks']}
    row['compile_only'] = [c['name'] for c in data['checks'] if c['coverage'] == 'compile' or c['check_only']]
    if 'windows' in data:
        win = data['windows']
        row['windows'] = dict(summary=win['summary'], covered=win['covered'])
        row['compile_only'] += ['windows/' + c['name'] for c in win['checks'] if c['check_only']]
    return row


def print_compact(row):
    title = f"{row['worktree']}  {row['status']}"
    if row['status'] == 'unavailable':
        print(f"{title}  {row['next']}")
        return
    scope = 'explicit paths' if row['focused'] else f"diff against {row['base']}"
    took = f"{row['elapsed_seconds']} s" if row['finished'] else f"started {row['started_at'][:19]} UTC"
    print(f"{title}  {row['head'][:10]}  {row['platform']} {row['mode']} ({scope})  "
          f"{row['path_count']} files  {took}")
    if row['unchecked_count']:
        print(f"  Files without a matching check: {row['unchecked_count']}")
    if row['compile_only']:
        print('  Includes compile-only coverage: ' + ', '.join(row['compile_only']))
    if 'windows' in row:
        print('  Covered on Windows: ' + (', '.join(row['windows']['covered']) or 'none'))
    if row['remaining'] and row['status'] != 'partial':
        print('  Remaining: ' + ', '.join(row['remaining']))
    print(f"  {row['next']}  Logs: {row['log_dir']}")


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('run', nargs='?', type=pathlib.Path, help='check log directory or summary.json (default: latest here)')
    parser.add_argument('--windows', nargs='+', type=pathlib.Path,
                        help='one trusted Windows run or two complementary summaries for this clean Linux --local diff')
    parser.add_argument('--compact', action='store_true', help='omit item lists and per-check details')
    parser.add_argument('--worktrees', nargs='+', type=pathlib.Path, metavar='DIR',
                        help='compact status for the latest local check in each listed worktree')
    parser.add_argument('--json', action='store_true')
    args = parser.parse_args(argv)
    if args.worktrees and (args.run or args.windows):
        parser.error('--worktrees reads the latest local runs only, omit RUN and --windows')
    rows = []
    code = 0
    for root in args.worktrees or [dev.ROOT]:
        root = root.resolve()
        try:
            # Preserve --windows FILE RUN, where RUN is the positional Linux report.
            if not args.run and args.windows and len(args.windows) == 2:
                second = args.windows[1]
                path = second / 'summary.json' if second.is_dir() else second
                if json.loads(path.read_text(encoding='utf-8-sig'), object_pairs_hook=unique_fields)['platform'] == 'linux':
                    args.run = args.windows.pop()
            data = read_summary(root, args.run, args.windows)
            row = compact(data) if args.compact or args.worktrees else data
        except (OSError, ValueError, KeyError, TypeError, RecursionError) as e:
            row = dict(worktree=str(root), status='unavailable', passed=False, next=str(e))
        rows.append(row)
        code = max(code, 2 if row['status'] == 'unavailable' else int(row['status'] != 'passed'))
    if args.json:
        print(json.dumps(rows if args.worktrees else rows[0], indent=None if args.compact or args.worktrees else 2))
    elif args.compact or args.worktrees:
        for row in rows:
            print_compact(row)
    elif rows[0]['status'] == 'unavailable':
        print(rows[0]['next'], file=sys.stderr)
    else:
        data = rows[0]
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
        print(f"Logs: {data['log_dir']}\nNext: {data['next']}")
    return code
