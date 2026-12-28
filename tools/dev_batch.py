"""Run a frozen team's combined check, then resume with trusted laptop evidence before WIP CI."""
import argparse, pathlib, re, subprocess, sys

import dev, dev_handoff, dev_reuse, dev_team


def verify_team(batch, head):
    tasks = dev_team.report(batch)['tasks']
    for task in tasks:
        if task['status'] != 'done' or task['dirty'] is not False:
            raise ValueError(f"{task['task']} needs a completed handoff from a clean worktree.")
        tip = task['head']
        if not re.fullmatch('[a-f0-9]{40}', tip) or subprocess.run(
                ['git', 'merge-base', '--is-ancestor', tip, head], cwd=dev.ROOT, stderr=subprocess.DEVNULL).returncode:
            raise ValueError(f"{task['task']} is absent from {head}. Check the integration and handoff.")
    if not tasks or not dev_handoff.clean_candidate(dev.ROOT, head, dev_handoff.snapshot(dev.ROOT)):
        raise ValueError('Need a complete team and a clean, matching candidate.')


def main(argv):
    parser = argparse.ArgumentParser(prog='dev.py batch', description=__doc__)
    parser.add_argument('batch', type=dev_team.identifier, help='team name and suffix of wip/<batch>')
    parser.add_argument('--expect-head', required=True, type=str.lower, metavar='SHA')
    parser.add_argument('--base', default='origin/main')
    parser.add_argument('--windows', nargs='+', type=pathlib.Path,
                        help='resume with one trusted Windows run or both halves')
    parser.add_argument('--dispatch-macs', action='store_true', help='start missing macOS and iOS checks on the pushed WIP')
    args = parser.parse_args(argv)
    if not re.fullmatch('[0-9a-f]{40}', args.expect_head):
        parser.error('provide a full candidate SHA')
    if args.dispatch_macs and not args.windows:
        parser.error('--dispatch-macs requires a trusted --windows summary')
    try:
        verify_team(args.batch, args.expect_head)
        if not args.windows:
            return dev.main(['check', '--local', '--reuse', '--base', args.base, '--expect-head', args.expect_head])
        root = dev.ROOT
        folder = dev.default_log_root() / dev.worktree_name(root)
        with dev_reuse.owner(root, folder, args.expect_head, 0) as (proof, _):
            args.base_commit = dev_handoff.base_commit(root, args.base)
            dev_reuse.verified(root, args, proof, dev_reuse.inputs(root, args), windows=args.windows)
            if not args.dispatch_macs:
                print(f"Combined checks passed for {args.expect_head}. Review the batch before pushing wip/{args.batch}.")
                return 0
            # The dispatch is explicit. Never push, advance main, tag, or publish from this command.
            return subprocess.call([sys.executable, '-B', str(root / 'tools' / 'ci.py'), f'wip/{args.batch}',
                                    '--resume', '--events', '--expect-head', args.expect_head,
                                    '--dispatch', 'macos,ios'], cwd=root)
    except (OSError, ValueError, TypeError, KeyError, RecursionError, SystemExit) as error:
        print(f'Batch stopped. {error}', file=sys.stderr)
        return 2
