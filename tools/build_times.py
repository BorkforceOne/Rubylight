"""Measure a batch of completed Actions runs, including retries. Reads metadata only.

python3 tools/build_times.py 51838080664 51839611090 nightjar:51840253716 --json
python3 tools/build_times.py --before before/*.json --after after/*.json
"""
import argparse, datetime, json, pathlib, re, statistics, subprocess, sys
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
    if not isinstance(value, str) or not re.search(r'(?:Z|[+-]\d\d(?::?[0-5]\d)?)$', value):
        raise ValueError('include a valid time zone in each timestamp')
    dt = datetime.datetime.fromisoformat(value.replace('Z', '+00:00'))
    if dt.tzinfo is None:
        raise ValueError('include a date, time and time zone in each timestamp')
    return int(dt.timestamp())


def elapsed(start, end):
    if start and end:
        seconds = timestamp(end) - timestamp(start)
        if seconds >= 0:
            return seconds
    return None


def summarize(repo, run, jobs):
    """Keep only actual attempts. GitHub copies earlier successes into partial reruns."""
    seen, rows, intervals = set(), [], []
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
        if duration is None:
            raise ValueError(f"{repo} run {run['id']} has incomplete job times")
        if not unassigned:
            intervals.append((timestamp(start), timestamp(end)))
        phases = {s['name']: elapsed(s.get('started_at'), s.get('completed_at'))
                  for s in job.get('steps', []) if s['name'] in PHASES and s['conclusion'] != 'skipped'}
        rows.append(dict(name=job['name'], attempt=attempt, conclusion=job['conclusion'],
                         created_at=job.get('created_at'), started_at=None if unassigned else start, completed_at=end,
                         start_delay_seconds=None if unassigned else delay, execution_seconds=duration,
                         cancelled_wait_seconds=delay if unassigned else None, phases_seconds=phases))
    if run['status'] != 'completed':
        raise ValueError(f"{repo} run {run['id']} needs completed jobs for every attempt")
    last, retry_seconds = attempt_times(rows, timestamp(run['created_at']), run['run_attempt'])
    return dict(repo=repo, id=run['id'], sha=run['head_sha'], conclusion=run['conclusion'],
                created_at=run['created_at'], last_job_at=last, elapsed_seconds=elapsed(run['created_at'], last),
                retries=run['run_attempt'] - 1, retry_seconds=retry_seconds, jobs=rows), intervals


def batch(results, pushed_at=None, ready_at=None, approved_at=None):
    """The selected runs may overlap. Retry time is included in elapsed time."""
    runs = [run for run, _ in results]
    first = min((run['created_at'] for run in runs), key=timestamp)
    last = max((run['last_job_at'] for run in runs), key=timestamp)
    if pushed_at and elapsed(pushed_at, first) is None:
        raise ValueError('push must precede the selected runs')
    start = pushed_at or first
    ready, approval = elapsed(start, ready_at), elapsed(ready_at, approved_at)
    if ready_at and elapsed(last, ready_at) is None:
        raise ValueError('--ready-at must include the last selected job')
    if approved_at and approval is None:
        raise ValueError('supply --ready-at before --approved-at')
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


def attempt_times(jobs, first, count):
    """Jobs can overlap within an attempt. A rerun starts after the previous attempt."""
    starts, ends = {}, {}
    for job in jobs:
        end = timestamp(job['completed_at'])
        unassigned = job['started_at'] is None and job['conclusion'] == 'cancelled'
        start = end if unassigned else timestamp(job['started_at'])
        if not first <= start <= end or end - start != job['execution_seconds']:
            raise ValueError('inconsistent job times')
        attempt = job['attempt']
        starts[attempt] = min(starts.get(attempt, start), start)
        ends[attempt] = max(ends.get(attempt, end), end)
    if not ends or len(ends) != count or sorted(ends) != list(range(1, count + 1)):
        raise ValueError('need completed jobs for every attempt')
    if any(starts[n] < ends[n - 1] for n in range(2, count + 1)):
        raise ValueError('retry started before the previous attempt finished')
    return max((job['completed_at'] for job in jobs), key=timestamp), ends[count] - ends[1]


def sample(data, seen):
    """Recheck a saved batch. Count each repository's runs once across both groups."""
    start, ready = timestamp(data['start_at']), timestamp(data['ready_at'])
    approval = None if data['approved_at'] is None else timestamp(data['approved_at']) - ready
    if data['start_source'] != 'push' or ready <= start or data['to_ready_seconds'] != ready - start:
        raise ValueError('need an observed push and a later ready time matching the saved duration')
    if approval != data['approval_seconds'] or (approval is not None and approval < 0):
        raise ValueError('inconsistent approval wait')
    projects, ends = set(), []
    for run in data['runs']:
        repo, number = run['repo'], run['id']
        if repo not in ('Rubylight', 'nightjar') or type(number) is not int or number <= 0:
            raise ValueError('invalid project or run ID')
        if (repo, number) in seen:
            raise ValueError(f'duplicate run {repo} {number}')
        seen.add((repo, number))
        first, last = timestamp(run['created_at']), timestamp(run['last_job_at'])
        if not start <= first <= last <= ready or last - first != run['elapsed_seconds']:
            raise ValueError(f'inconsistent times for {repo} run {number}')
        end, retry = attempt_times(run['jobs'], first, run['retries'] + 1)
        if timestamp(end) != last or retry != run['retry_seconds']:
            raise ValueError(f"inconsistent retry history for run {number}")
        ends.append(last)
        if run['conclusion'] == 'success':
            projects.add(repo)
    if projects != {'Rubylight', 'nightjar'}:
        raise ValueError('need a successful run from each project')
    if max(ends) != timestamp(data['last_job_at']) or max(ends) - start != data['elapsed_seconds']:
        raise ValueError('inconsistent batch end')
    return start, ready, approval


def compare(before, after):
    """Measure push to ready, including retries, without adding overlapping job durations."""
    if min(len(before), len(after)) < 5:
        raise ValueError('need at least five saved batches each for --before and --after')
    seen, previous = set(), None
    report = {}
    for label, paths in [('before', before), ('after', after)]:
        samples, waits, approvals = [], [], []
        for path in paths:
            try:
                samples.append(sample(json.loads(path.read_text(encoding='utf-8-sig')), seen))
            except (KeyError, TypeError, ValueError) as error:
                raise ValueError(f'{path}: {error}') from error
        for start, ready, approval in sorted(samples, key=lambda row: row[0]):
            if previous is not None and start < previous:
                raise ValueError('batches must be disjoint, with --before preceding --after')
            previous = ready
            waits.append(ready - start)
            if approval is not None:
                approvals.append(approval)
        report[label] = dict(batches=len(waits), median_to_ready_seconds=statistics.median(waits),
                             approvals=len(approvals),
                             median_approval_seconds=statistics.median(approvals) if approvals else None)
    baseline = report['before']['median_to_ready_seconds']
    reduction = 100 * (baseline - report['after']['median_to_ready_seconds']) / baseline
    return dict(report, reduction_percent=round(reduction, 2), target_percent=25, timing_target_met=reduction >= 25,
                limits='Includes retries. Verify comparable workloads, complete history and equivalent check coverage.')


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

    if 'before' in report:
        for label in ('before', 'after'):
            group = report[label]
            print(f"{label} ({group['batches']} batches) median push to ready {fmt(group['median_to_ready_seconds'])}, "
                  f"median approval wait {fmt(group['median_approval_seconds'])} ({group['approvals']} approvals)")
        print(f"Median wait reduction {report['reduction_percent']}% "
              f"({report['target_percent']}% timing target {'met' if report['timing_target_met'] else 'missed'})")
        print(report['limits'])
        return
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
    for group in ('before', 'after'):
        parser.add_argument('--' + group, action='extend', nargs='+', type=pathlib.Path, default=[], metavar='REPORT',
                            help=f'offline comparison, at least five saved JSON batches {group} the change')
    parser.add_argument('--json', action='store_true')
    args = parser.parse_args(argv)
    comparing = args.before or args.after
    if comparing and (args.runs or args.log or args.pushed_at or args.ready_at or args.approved_at):
        parser.error('compare saved JSON reports separately from gathering timings')
    if not comparing and not args.runs and (not args.log or args.pushed_at or args.ready_at or args.approved_at):
        parser.error('specify completed runs for CI timings or --log alone for local timings')
    try:
        if comparing:
            report = compare(args.before, args.after)
        else:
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
