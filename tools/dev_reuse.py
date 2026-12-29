"""One combined check per worktree. Only an unchanged local success can satisfy a second caller."""
import contextlib, hashlib, json, pathlib, platform, shutil, sys, time

import build_lock
import dev
import dev_handoff


# Ephemeral session, shell, and agent harness variables that never affect build or test outputs.
EPHEMERAL_ENV_KEYS = frozenset({
    build_lock.LANES_ENV,
    'SHLVL', 'PWD', 'OLDPWD', '_',
    'TERM_SESSION_ID', 'WT_SESSION', 'INVOCATION_ID', 'JOURNAL_STREAM',
    'SSH_CONNECTION', 'SSH_CLIENT', 'SSH_TTY',
    'CLAUDECODE', 'GEMINI_HOME',
})
EPHEMERAL_ENV_PREFIXES = (
    'CODEX_', 'ANTIGRAVITY_', 'AGY_', 'CLAUDE_', 'T3_', 'T3CODE_', 'HERMES_',
)


def inputs(root, args):
    # Keep environment values and machine details out of the logs. Catch in-place
    # tool updates as well as a changed PATH or a different Python interpreter.
    env = build_lock.environ_copy()
    # Ignore shell depth and per-call agent/harness metadata so identical invocations reuse passes.
    for key in [k for k in env if k in EPHEMERAL_ENV_KEYS or k.startswith(EPHEMERAL_ENV_PREFIXES)]:
        env.pop(key, None)
    home = pathlib.Path.home()
    cargo = pathlib.Path(env.get('CARGO_HOME') or home / '.cargo')
    gradle = pathlib.Path(env.get('GRADLE_USER_HOME') or home / '.gradle')
    files = {root / 'client/local.properties', gradle / 'gradle.properties', cargo / 'config', cargo / 'config.toml'}
    for folder, *_ in dev.NPM_CHECKS.values():
        files.update(dev.npm_config_files(root / folder, env))
    settings = [(str(p), file_digest(p)) for p in sorted(files) if p.is_file()]
    stamps = []
    for name in (sys.executable, 'git', 'cargo', 'rustc', 'cargo-nextest', 'node', 'npm', 'java', 'pwsh'):
        if path := shutil.which(name):
            stamp = pathlib.Path(path).stat()
            stamps.append((path, stamp.st_size, stamp.st_mtime_ns))
    values = (platform.uname(), sys.version, sys.flags, env, settings, stamps,
              getattr(args, 'incremental', False), getattr(args, 'keep_going', False))
    return hashlib.sha256(json.dumps(values, sort_keys=True).encode()).hexdigest()


def file_digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def npm_lock(root, name):
    """Fingerprint npm's installed tree before releasing the web lane."""
    return file_digest(root / dev.NPM_CHECKS[name][0] / 'node_modules/.package-lock.json')


def unchanged(root, args, key, data):
    return key == inputs(root, args) and all(
        row['npm_lock'] == npm_lock(root, row['name']) for row in data['checks']
        if row['kind'] == 'web' and row['result'] == 'PASS')


def receipt(key, summary):
    return hashlib.sha256(key.encode() + json.dumps(summary, sort_keys=True).encode()).hexdigest()


def windows_pending(data):
    return (data['platform'] == 'linux' and data['status'] == 'partial' and data['remaining']
            and all(row['result'] == 'PASS' or (
                row['result'] == 'SKIP' and row['name'] in dev_handoff.WINDOWS_SUITES
                and row['items'] and row['detail'].startswith('windows-only:')) for row in data['checks']))


@contextlib.contextmanager
def owner(root, folder, head, timeout):
    slot = build_lock.HandleSlot(folder / f'combined-{dev.checkout_digest(root)}.lock')
    deadline = time.monotonic() + timeout
    waited = False
    try:
        while not slot.try_take(f'combined {head}'):
            if not waited:
                print(f'Waiting for {slot.holder()} (up to {timeout:g} s)', flush=True)
                waited = True
            left = deadline - time.monotonic()
            if left <= 0:
                raise TimeoutError('Combined check still busy. No lock removed.')
            time.sleep(min(left, .5))
        yield slot.path.with_suffix('.passed'), waited
    finally:
        slot.release()


def newest(folder):
    # A newer run may have died before writing a summary.
    return max((d for d in folder.iterdir() if d.is_dir()), default=None)


def verified(root, args, proof, key, merge_base=None, paths=None, windows=None, macos=None):
    """Read only the latest local evidence, under the combined lock."""
    latest = newest(proof.parent)
    if not latest:
        raise ValueError('No previous combined run.')
    data = dev_handoff.read_summary(root, latest)
    del data['log_dir']
    scope = data['scope']
    if data['status'] != 'passed' and not (windows and data['status'] == 'partial'):
        raise ValueError(f"{data['status']}. Logs: {latest}")
    if (data['worktree'] != str(root) or scope['base'] != args.base or data['head'] != args.expect_head
            or scope.get('expect_head') != args.expect_head or scope.get('base_commit') != args.base_commit
            or proof.read_text() != receipt(key, data)):
        raise ValueError(f'No matching combined check receipt. Logs: {latest}')
    if windows or macos:
        if dev_handoff.combine(data, root, windows, macos=macos)['status'] != 'passed':
            raise ValueError('The trusted remote run does not cover all outstanding checks.')
    else:
        dev_handoff.check_plan(data, root, dev_handoff.sys.platform, args.expect_head, merge_base, paths)
    if (not dev_handoff.current(data, root, None) or not unchanged(root, args, key, data)
            or newest(proof.parent) != latest):
        raise ValueError(f'Combined check superseded. Logs: {latest}')
    return latest


def combined(root, args, log_dir, merge_base, paths, run_checks):
    """Wait outside the build lanes. Followers never start a second copy, even on failure."""
    try:
        with owner(root, log_dir.parent, args.expect_head, args.lock_timeout) as (proof, waited):
            key = inputs(root, args)
            try:
                latest = verified(root, args, proof, key, merge_base, paths)
            except (OSError, KeyError, TypeError, ValueError, RecursionError) as error:
                if waited:
                    print(f'No matching verified pass after waiting. {error}', file=sys.stderr)
                    return 1
            else:
                print(f'Reused verified local check for {args.expect_head}. Logs: {latest}')
                return 0

            proof.unlink(missing_ok=True)
            summary = run_checks(lambda data: unchanged(root, args, key, data))
            if summary['status'] != 'passed' and not windows_pending(summary):
                return 1
            if not unchanged(root, args, key, summary) or newest(proof.parent) != log_dir:
                print('Combined check superseded. Rerun before reuse.', file=sys.stderr)
                return 1
            proof.write_text(receipt(key, summary))
            return int(summary['status'] != 'passed')
    except OSError as error:
        print(f'Combined check failed: {error}', file=sys.stderr)
        return 1
