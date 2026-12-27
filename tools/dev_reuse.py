"""One combined check per worktree. Only an unchanged local success can satisfy a second caller."""
import hashlib, json, pathlib, platform, shutil, sys, time

import build_lock
import dev
import dev_handoff


def inputs(root, args):
    # Keep environment values and machine details out of the logs. Catch in-place
    # tool updates as well as a changed PATH or a different Python interpreter.
    env = build_lock.environ_copy()
    # Stage locks and agent invocation IDs vary even within one build environment.
    for key in (build_lock.LANES_ENV, 'CODEX_SESSION_ID', 'CODEX_THREAD_ID', 'CODEX_TOOL_CALL_ID'):
        env.pop(key, None)
    home = pathlib.Path.home()
    cargo = pathlib.Path(env.get('CARGO_HOME') or home / '.cargo')
    gradle = pathlib.Path(env.get('GRADLE_USER_HOME') or home / '.gradle')
    files = [root / 'client/local.properties', gradle / 'gradle.properties', cargo / 'config', cargo / 'config.toml',
             home / '.npmrc', *(root / folder / '.npmrc' for folder, *_ in dev.NPM_CHECKS.values())]
    if env.get('NPM_CONFIG_USERCONFIG'):
        files.append(pathlib.Path(env['NPM_CONFIG_USERCONFIG']))
    for name in (sys.executable, 'git', 'cargo', 'rustc', 'cargo-nextest', 'node', 'npm', 'java', 'pwsh'):
        if path := shutil.which(name):
            files.append(pathlib.Path(path))
    stamps = []
    for path in files:
        if path.is_file():
            stamp = path.stat()
            stamps.append((str(path), stamp.st_size, stamp.st_mtime_ns))
    values = (platform.uname(), sys.version, sys.flags, env, stamps, args.incremental, args.keep_going)
    return hashlib.sha256(json.dumps(values, sort_keys=True).encode()).hexdigest()


def receipt(root, key, summary):
    digest = hashlib.sha256(key.encode() + json.dumps(summary, sort_keys=True).encode())
    # npm ci may install dependencies during the run, so compare the result.
    for row in summary['checks']:
        if row['kind'] == 'web':
            installed = root / dev.NPM_CHECKS[row['name']][0] / 'node_modules/.package-lock.json'
            if installed.is_file():
                digest.update(installed.read_bytes())
    return digest.hexdigest()


def matches(data, root, args, merge_base, paths):
    scope = data['scope']
    if (data['status'] != 'passed' or data['worktree'] != str(root) or scope['base'] != args.base
            or scope.get('expect_head') != args.expect_head or scope.get('base_commit') != args.base_commit):
        return False
    dev_handoff.check_plan(data, root, sys.platform, args.expect_head, merge_base, paths)
    return dev_handoff.current(data, root, None)


def combined(root, args, log_dir, merge_base, paths, run_checks):
    """Wait outside the build lanes. Followers never start a second copy, even on failure."""
    folder = log_dir.parent
    slot = build_lock.HandleSlot(folder / f'combined-{dev.checkout_digest(root)}.lock')
    proof = slot.path.with_suffix('.passed')
    deadline = time.monotonic() + args.lock_timeout
    waited = False
    try:
        while not slot.try_take(f'combined {args.expect_head}'):
            if not waited:
                print(f'Waiting for {slot.holder()} (up to {args.lock_timeout:g} s)', flush=True)
                waited = True
            left = deadline - time.monotonic()
            if left <= 0:
                print('Combined check still busy. No lock removed.', file=sys.stderr)
                return 1
            time.sleep(min(left, .5))

        key = inputs(root, args)
        # Inspect only the newest run, even if it died before writing a summary.
        latest = max((d for d in folder.iterdir() if d.is_dir()), default=None)
        status = 'unavailable'
        if latest:
            try:
                data = dev_handoff.read_summary(root, latest)
                status = data['status']
                del data['log_dir']
                if (proof.read_text() == receipt(root, key, data) and matches(data, root, args, merge_base, paths)
                        and key == inputs(root, args)):
                    print(f'Reused verified local check for {args.expect_head}. Logs: {latest}')
                    return 0
            except (OSError, KeyError, TypeError, ValueError, RecursionError):
                pass
        if waited:
            print(f'No matching verified pass after waiting (latest: {status}). Logs: {latest or folder}',
                  file=sys.stderr)
            return 1

        # Invalidate first. Interruption, failure, skips or input drift must not
        # leave an older success eligible for the next request.
        proof.unlink(missing_ok=True)
        summary = run_checks(lambda: key == inputs(root, args))
        if summary['status'] != 'passed':
            return 1
        proof.write_text(receipt(root, key, summary))
        return 0
    except OSError as error:
        print(f'Combined check failed: {error}', file=sys.stderr)
        return 1
    finally:
        slot.release()
