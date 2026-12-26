"""Measure a batch of completed Actions runs, including retries. Reads metadata only.

python3 tools/build_times.py 51838080664 51839611090 nightjar:51840253716 --json
"""
import argparse, datetime, json, pathlib, re, subprocess, sys
from concurrent.futures import ThreadPoolExecutor
import log_digest

# Composite actions are a single step in the API. Never infer test time from Test Rust.
PHASES = {
    'Test Rust', 'Build and package Rust', 'Sign release binaries', 'Sign display driver catalog',
    'Sign installer', 'Run ./.github/actions/windows-package', 'Run ./client/.github/actions/windows-package',
    'Run ./.github/actions/windows-libraries', 'Run ./client/.github/actions/windows-libraries',
    'Log in to SimplySign', 'Sign', 'Unsigned',
}


def fetch(spec):
    if not re.fullmatch(r'(nightjar:)?[1-9][0-9]*', spec):
        raise ValueError(f'expected RUN_ID or nightjar:RUN_ID, got {spec!r}')
    repo = 'nightjar' if ':' in spec else 'Rubylight'
    path = f'repos/RamazanKara/{repo}/actions/runs/{spec.split(":")[-1]}'

    def get(*args):
        return json.loads(subprocess.check_output(['gh', 'api', *args], timeout=60))

    run = get(path)
    pages = get(path + '/jobs?filter=all&per_page=100', '--paginate', '--slurp')
    jobs = [job for page in pages for job in page['jobs']]
    if not pages or len(jobs) != pages[0]['total_count']:
        raise ValueError(f'{spec} has incomplete job history')
    return summarize(repo, run, jobs)


def timestamp(value):
    dt = datetime.datetime.fromisoformat(value.replace('Z', '+00:00'))
    if dt.tzinfo is None:
        raise ValueError('include a time zone in each timestamp')
    return int(dt.timestamp())


def elapsed(start, end):
    if start and end:
        seconds = timestamp(end) - timestamp(start)
        if seconds >= 0:
            return seconds
    return None


def summarize(repo, run, jobs):
    """Keep only actual attempts. GitHub copies earlier successes into partial reruns."""
    seen, rows, intervals, ends = set(), [], [], {}
    for job in sorted(jobs, key=lambda j: j['run_attempt']):
        if job['conclusion'] == 'skipped':
            continue
        attempt, start, end = job['run_attempt'], job['started_at'], job['completed_at']
        key = job['name'], start, end, job.get('runner_id')
        if key in seen:
            continue
        seen.add(key)
        # A cancelled job can have a synthetic start equal to creation without ever getting a runner.
        unassigned = not job.get('runner_id') and not job.get('steps') and job['conclusion'] == 'cancelled'
        delay = elapsed(job.get('created_at'), end if unassigned else start)
        duration = 0 if unassigned else elapsed(start, end)
        if duration is None or elapsed(run['created_at'], end if unassigned else start) is None:
            raise ValueError(f"{repo} run {run['id']} has incomplete job times")
        ends[attempt] = max(ends.get(attempt, ''), end)
        if not unassigned:
            intervals.append((timestamp(start), timestamp(end)))
        phases = {s['name']: elapsed(s.get('started_at'), s.get('completed_at'))
                  for s in job.get('steps', []) if s['name'] in PHASES and s['conclusion'] != 'skipped'}
        rows.append(dict(name=job['name'], attempt=attempt, conclusion=job['conclusion'],
                         created_at=job.get('created_at'), started_at=None if unassigned else start, completed_at=end,
                         start_delay_seconds=None if unassigned else delay, execution_seconds=duration,
                         cancelled_wait_seconds=delay if unassigned else None, phases_seconds=phases))
    if run['status'] != 'completed' or set(ends) != set(range(1, run['run_attempt'] + 1)):
        raise ValueError(f"{repo} run {run['id']} needs completed jobs for every attempt")
    last = max(ends.values())
    return dict(repo=repo, id=run['id'], sha=run['head_sha'], conclusion=run['conclusion'],
                created_at=run['created_at'], last_job_at=last, elapsed_seconds=elapsed(run['created_at'], last),
                retries=run['run_attempt'] - 1, retry_seconds=elapsed(ends[1], last), jobs=rows), intervals


def batch(results, pushed_at=None, ready_at=None, approved_at=None):
    """The selected runs may overlap. Retry time is included in elapsed time."""
    runs = [run for run, _ in results]
    first = min(run['created_at'] for run in runs)
    last = max(run['last_job_at'] for run in runs)
    if pushed_at and elapsed(pushed_at, first) is None:
        raise ValueError('push must precede the selected runs')
    start = pushed_at or first
    ready, approval = elapsed(start, ready_at), elapsed(ready_at, approved_at)
    if (ready_at and ready is None) or (approved_at and approval is None):
        raise ValueError('supply ordered timestamps, with --ready-at before --approved-at')
    active, cursor = 0, timestamp(first)
    intervals = sorted(i for _, spans in results for i in spans)
    for begin, end in intervals:
        active += max(0, end - max(begin, cursor))
        cursor = max(cursor, end)
    return dict(start_at=start, start_source='push' if pushed_at else 'first run created', last_job_at=last,
                elapsed_seconds=elapsed(start, last), active_seconds=active,
                first_start_delay_seconds=intervals[0][0] - timestamp(first) if intervals else None,
                ready_at=ready_at, approved_at=approved_at, to_ready_seconds=ready, approval_seconds=approval,
                runs=runs)


def local_times(path):
    """Extract only durations, never commands, paths or other log text."""
    builds, tests, links = [], [], []
    with path.open(encoding='utf-8-sig', errors='replace') as lines:
        for line in lines:
            line = log_digest.ISO_TS_RE.sub('', log_digest.ANSI_RE.sub('', line)).strip()
            cargo = re.match(r'Finished `[\w-]+` profile .*target\(s\) in (?:(\d+)m )?(\d+(?:\.\d+)?)s$', line)
            if cargo:
                builds.append(60 * int(cargo[1] or 0) + float(cargo[2]))
            summary = re.match(r'Summary \[\s*(\d+(?:\.\d+)?)s\]', line)
            if summary:
                tests.append(float(summary[1]))
            # lld-link /time also lists individual phases, which overlap this total.
            link = re.fullmatch(r'Total Linking Time:\s+(\d+) ms \(100\.0%\)', line)
            if link:
                links.append(int(link[1]) / 1000)
    return dict(cargo_build_including_link_seconds=builds or None, nextest_seconds=tests or None,
                lld_link_seconds=links or None)


def display(report):
    def fmt(seconds):
        return f'{seconds}s' if seconds is not None else 'unavailable'

    if report.get('runs'):
        print(f"From {report['start_source']} to last job {fmt(report['elapsed_seconds'])}, "
              f"jobs active {fmt(report['active_seconds'])}, "
              f"first run to first start {fmt(report['first_start_delay_seconds'])}")
        print(f"To ready {fmt(report['to_ready_seconds'])}, approval wait {fmt(report['approval_seconds'])}")
    for run in report.get('runs', []):
        print(f"{run['repo']} {run['id']} {run['sha'][:8]} {run['conclusion']} {fmt(run['elapsed_seconds'])} "
              f"including {run['retries']} retries ({fmt(run['retry_seconds'])})")
        for job in run['jobs']:
            wait = (f"waited {fmt(job['cancelled_wait_seconds'])} without a runner" if job['started_at'] is None
                    else f"start delay {fmt(job['start_delay_seconds'])}, execution {fmt(job['execution_seconds'])}")
            print(f"  #{job['attempt']} {job['name']} {job['conclusion']} ({wait})")
            for name, seconds in job['phases_seconds'].items():
                print(f'    {name} {fmt(seconds)}')
    for index, log in enumerate(report['local_logs'], 1):
        for label, times in log.items():
            print(f"Log {index} {label} {', '.join(map(fmt, times)) if times else 'unavailable'}")
    print(report['limits'])


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('runs', nargs='*', metavar='[nightjar:]RUN_ID')
    parser.add_argument('--log', action='append', type=pathlib.Path, default=[],
                        help='local Cargo, nextest or lld-link /time log, repeatable')
    parser.add_argument('--pushed-at', help='first batch push (ISO 8601), defaults to first run creation')
    parser.add_argument('--ready-at', help='observed time both projects were ready for approval (ISO 8601)')
    parser.add_argument('--approved-at', help='observed approval time (ISO 8601)')
    parser.add_argument('--json', action='store_true')
    args = parser.parse_args(argv)
    if not args.runs and (not args.log or args.pushed_at or args.ready_at or args.approved_at):
        parser.error('specify completed runs for CI timings or --log alone for local timings')
    try:
        with ThreadPoolExecutor(max_workers=3) as pool:
            results = list(pool.map(fetch, dict.fromkeys(args.runs)))
        report = batch(results, args.pushed_at, args.ready_at, args.approved_at) if results else {}
        report['local_logs'] = [local_times(path) for path in args.log]
        report['limits'] = ('Actions steps bundle compilation, linking and tests or packaging. '
                            'Separate timings are unavailable from job metadata. '
                            'Local samples are separate from CI totals. Cargo build times include linking.')
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
        if args.json:
            print(json.dumps(dict(unavailable=str(error))))
        else:
            print(f'Timing unavailable: {error}', file=sys.stderr)
        return 1
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        display(report)
    return 0


if __name__ == '__main__':
    sys.exit(main())
