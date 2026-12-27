"""Share one local page of task ownership, handoffs and reported usage across Git worktrees."""
import argparse, datetime, hashlib, json, pathlib, re, time

import build_lock, dev, dev_handoff

METRICS = ('input_tokens', 'cached_tokens', 'output_tokens', 'messages', 'compactions')
NOTES = ('changes', 'checks', 'log', 'risks')


def identifier(name):
    if not re.fullmatch(r'[a-zA-Z0-9][a-zA-Z0-9._-]{0,63}', name):
        raise ValueError('Use 1-64 letters, digits, ._- starting with a letter or digit.')
    return name


def note(text):
    if not text.strip() or not text.isprintable() or len(text) > 240:
        raise ValueError('Use a short single-line note (up to 240 characters).')
    return text.strip()


def scope(text):
    path = pathlib.PurePosixPath(note(text).replace('\\', '/'))
    if (path.is_absolute() or not path.parts or '..' in path.parts
            or any(c in str(path) for c in ':*?[]')):
        raise ValueError('Provide literal repository-relative files or directories.')
    return str(path)


def repository(root):
    try:
        top, common = dev.git('rev-parse', '--path-format=absolute', '--show-toplevel', '--git-common-dir',
                              root=root).splitlines()
    except SystemExit as exc:
        raise ValueError(f'Cannot read worktree at {root}') from exc
    if not dev.same_path(top, root):
        raise ValueError(f'Expected a worktree root at {root}')
    return dev.path_key(common)


def snapshot(root):
    if root != dev.ROOT and repository(root) != repository(dev.ROOT):
        raise ValueError('Choose a worktree of this repository.')
    try:
        return dev_handoff.snapshot(root)
    except SystemExit as exc:
        raise ValueError(f'Cannot read checkout at {root}') from exc


def state_path(batch):
    key = hashlib.sha256(repository(dev.ROOT).encode()).hexdigest()[:16]
    folder = (build_lock.default_directory() / 'unified' / 'dev-team').resolve()
    if folder.is_relative_to(dev.ROOT):
        raise ValueError('Use a cache directory outside the checkout.')
    return folder / f'{key}-{identifier(batch)}.json'


def load(path, batch):
    text = build_lock.read(path)
    if text is None:
        return {}
    try:
        data = json.loads(text, object_pairs_hook=dev_handoff.unique_fields)
        tasks = data['tasks']
        if data['batch'] != batch or not isinstance(tasks, dict):
            raise ValueError
        for task, row in tasks.items():
            if (identifier(task) != row['task'] or row['status'] not in ('active', 'blocked', 'done')
                    or not row['paths'] or not isinstance(row['usage'], dict)):
                raise ValueError
            identifier(row['owner'])
        return tasks
    except (ValueError, KeyError, TypeError, RecursionError) as exc:
        raise ValueError(f'Invalid team page in {path}') from exc


def check_paths(tasks, task, paths):
    # Compare complete components, including case aliases on Windows.
    for name, row in tasks.items():
        if name == task or row['status'] == 'done':
            continue
        for path in paths:
            for other in row['paths']:
                a, b = (s.casefold() + '/' for s in (path, other))
                if a.startswith(b) or b.startswith(a):
                    raise ValueError(f"{path} overlaps {other} held by {row['owner']} ({name})")


def record(tasks, args):
    row = tasks.get(args.task)
    if args.action == 'claim':
        if row:
            raise ValueError(f"{args.task} already claimed by {row['owner']}. Use update.")
        root = args.worktree.resolve()
        row = dict(task=args.task, owner=args.owner, worktree=str(root), paths=sorted(set(args.paths)),
                   tests=args.tests, status='active', usage={}, **dict.fromkeys(NOTES))
        tasks[args.task] = row
    else:
        if not row or args.owner != row['owner']:
            raise ValueError(f'Only the registered owner can update {args.task}.')
        if args.status == 'done' and not (args.changes and args.checks):
            raise ValueError('Report --changes and --checks (including skips) with done.')
        if args.status == 'blocked' and not args.risks:
            raise ValueError('Describe the blocker in --risks.')
        updates = {k: getattr(args, k) for k in METRICS if getattr(args, k) is not None}
        if any(n < 0 for n in updates.values()):
            raise ValueError('Usage counts must be nonnegative.')
        row['usage'].update(updates)
        if not args.status:
            if not updates or any(getattr(args, k) for k in NOTES):
                raise ValueError('Specify --status for a handoff or provide usage counts.')
            return  # Updating counts alone must never revalidate old evidence.
        row.update(status=args.status, **{k: getattr(args, k) for k in NOTES})
        root = pathlib.Path(row['worktree'])
    check_paths(tasks, args.task, row['paths'])
    head, fingerprint = snapshot(root)
    row.update(head=head, fingerprint=fingerprint, updated_at=datetime.datetime.now(datetime.timezone.utc).isoformat())


def save(args):
    path = state_path(args.batch)
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    slot = build_lock.HandleSlot(path.with_suffix('.lock'))
    deadline = time.monotonic() + 5
    while not slot.try_take('team'):
        if time.monotonic() >= deadline:
            raise TimeoutError('Team page busy. Retry the update.')
        time.sleep(.05)
    try:
        tasks = load(path, args.batch)
        record(tasks, args)
        tmp = path.with_suffix('.tmp')
        tmp.write_text(json.dumps(dict(batch=args.batch, tasks=tasks)) + '\n', encoding='utf-8')
        # On Windows a reader can briefly prevent replacement.
        for attempt in range(4):
            try:
                tmp.replace(path)
                break
            except PermissionError:
                if attempt == 3:
                    raise
                time.sleep(.05)
    finally:
        slot.release()


def report(batch):
    """Read-only. Recheck completed handoffs against their original worktree."""
    tasks = load(state_path(batch), batch)
    if not tasks:
        raise ValueError(f'No tasks for batch {batch}.')
    rows, checked = [], {}
    for name in sorted(tasks):
        row = tasks[name]
        fingerprint = row.pop('fingerprint')
        row['dirty'] = fingerprint != hashlib.sha256().hexdigest() if fingerprint else None
        row['reported_status'] = row['status']
        if row['status'] == 'done':
            root = pathlib.Path(row['worktree'])
            if root not in checked:
                try:
                    checked[root] = snapshot(root)
                except (OSError, ValueError):
                    checked[root] = None
            if not fingerprint or not checked[root] or not checked[root][1]:
                row['status'] = 'unavailable'
            elif checked[root] != (row['head'], fingerprint):
                row['status'] = 'stale'
        rows.append(row)
    usage = {}
    for key in METRICS:
        values = [r['usage'][key] for r in rows if key in r['usage']]
        usage[key] = dict(total=sum(values) if values else None, reported=len(values))
    return dict(batch=batch, tasks=rows, usage=usage)


def show(data):
    count = len(data['tasks'])
    print(f"{data['batch']}  {count} tasks")
    for row in data['tasks']:
        dirty = {True: '+dirty', False: '', None: '+unknown'}[row['dirty']]
        print(f"{row['task']}  {row['owner']}  {row['status']}  {row['head'][:10]}{dirty}  {row['worktree']}")
        print(f"  {', '.join(row['paths'])}  tests: {row['tests']}")
        for key in NOTES:
            if row[key]:
                print(f"  {key}: {row[key]}")
    totals = [f"{key} {value['total']} ({value['reported']}/{count})"
              for key, value in data['usage'].items() if value['reported']]
    print('Reported usage  ' + ('  '.join(totals) if totals else 'unknown'))


def main(argv):
    parser = argparse.ArgumentParser(prog='dev.py team', description=__doc__)
    commands = parser.add_subparsers(dest='action', required=True)
    claim = commands.add_parser('claim', help='register an owner for disjoint files or directories')
    update = commands.add_parser('update', help='replace a handoff or submit cumulative usage counts')
    view = commands.add_parser('show', help='read current tasks and totals for a batch')
    for command in (claim, update, view):
        command.add_argument('batch', type=identifier)
    for command in (claim, update):
        command.add_argument('task', type=identifier)
        command.add_argument('--owner', required=True, type=identifier)
    claim.add_argument('--paths', type=scope, nargs='+', required=True, help='literal repository-relative paths')
    claim.add_argument('--tests', type=note, required=True, help='planned checks')
    claim.add_argument('--worktree', type=pathlib.Path, default=dev.ROOT)
    update.add_argument('--status', choices=['active', 'blocked', 'done'],
                        help='done needs --changes and --checks, blocked needs --risks. Omit for counts only.')
    update.add_argument('--changes', type=note, help='short summary including affected paths')
    update.add_argument('--checks', type=note, help='results and skips')
    update.add_argument('--log', type=note, help='path only, never paste logs or secrets')
    update.add_argument('--risks', type=note, help='blocker or remaining risk')
    for key in METRICS:
        update.add_argument('--' + key.replace('_', '-'), type=int, help='cumulative for this task, omit if unknown')
    view.add_argument('--json', action='store_true')
    args = parser.parse_args(argv)
    try:
        if args.action == 'show':
            data = report(args.batch)
            if args.json:
                print(json.dumps(data))
            else:
                show(data)
        else:
            save(args)
    except (OSError, ValueError, KeyError, TypeError) as e:
        parser.error(str(e))
    return 0
