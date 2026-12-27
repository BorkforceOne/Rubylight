"""Measure stale runs and build-lock waits from local dev check summaries, without reading logs."""
import argparse, collections, datetime, json, math, re

import dev


def summarize(folder, since, until):
    """Select by UTC run directory so older summaries without timestamps are counted as excluded."""
    start = since.strftime('%Y%m%d')
    stop = until.strftime('%Y%m%d') if until else None
    status = collections.Counter()
    excluded = finished = stale = waited = wait_seconds = longest = 0
    elapsed = stale_elapsed = 0
    for path in folder.glob('*/*/summary.json'):
        day = path.parent.name[:8]
        if not day.isdigit() or day < start or (stop and day >= stop):
            continue
        try:
            row = json.loads(path.read_text(encoding='utf-8-sig'))
            state, seconds = row['status'], row['elapsed_seconds']
            if (state not in ('passed', 'failed', 'partial', 'stale', 'incomplete', 'unverified')
                    or type(row['finished']) is not bool or type(seconds) not in (int, float)
                    or not math.isfinite(seconds) or seconds < 0):
                raise ValueError
            waits = [check['wait'] for check in row['checks']]
            if any(w != '' and not re.fullmatch(r'[0-9]+ s', w) for w in waits):
                raise ValueError
            waits = [int(w[:-2]) for w in waits if w]
        except (OSError, KeyError, TypeError, ValueError, OverflowError, RecursionError):
            excluded += 1
            continue
        status[state] += 1
        if not row['finished']:
            continue
        finished += 1
        elapsed += seconds
        if state == 'stale':
            stale += 1
            stale_elapsed += seconds
        if waits:
            waited += 1
            wait_seconds += sum(waits)
            longest = max(longest, *waits)
    return dict(since=since.isoformat(), until=until.isoformat() if until else None,
                statuses=dict(sorted(status.items())), excluded=excluded, finished=finished,
                elapsed_seconds=round(elapsed, 2), stale_finished=stale, stale_seconds=round(stale_elapsed, 2),
                runs_with_wait=waited, stage_wait_seconds=wait_seconds, longest_wait_seconds=longest)


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--since', type=datetime.date.fromisoformat, required=True, help='first UTC day, inclusive')
    parser.add_argument('--until', type=datetime.date.fromisoformat, help='last UTC boundary, exclusive')
    parser.add_argument('--json', action='store_true')
    args = parser.parse_args(argv)
    if args.until and args.until <= args.since:
        parser.error('--until must be after --since')
    data = summarize(dev.default_log_root(), args.since, args.until)
    if args.json:
        print(json.dumps(data))
    else:
        print(f"Local checks (UTC) from {data['since']} until {data['until'] or 'now'} "
              f"  {data['statuses']}  excluded {data['excluded']}")
        print(f"Finished {data['finished']}  stale {data['stale_finished']} ({data['stale_seconds']} s)  "
              f"waited {data['runs_with_wait']}  stage waits {data['stage_wait_seconds']} s "
              f"(longest {data['longest_wait_seconds']} s)")
        print('Durations are sums across runs or stages and can overlap.')
    return 0
