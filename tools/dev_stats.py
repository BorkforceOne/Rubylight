"""Measure stale runs, lock waits and build efficiency from local dev check summaries."""
import argparse, collections, datetime, json, math, re
from statistics import median

import dev


BUILD_KINDS = ('host', 'service', 'interop', 'client', 'gradle')


def _counts(metrics, *names):
    values = tuple(metrics.get(name) for name in names)
    if all(type(v) is int and 0 <= v < 2**63 for v in values):
        return values


def _trends(groups):
    """Compare recent medians with independent, earlier samples of the same selection."""
    alerts = []
    comparisons = 0
    for (name, _), samples in sorted(groups.items()):
        if len(samples) < 8:
            continue
        samples.sort(key=lambda s: s[0])
        for column, label in enumerate(('stage', 'Cargo', 'Gradle reuse', 'recompilations'), 1):
            previous = [s[column] for s in samples[-13:-3] if s[column] is not None]
            recent = [s[column] for s in samples[-3:]]
            if len(previous) < 5 or None in recent:
                continue
            comparisons += 1
            old, new = median(previous), median(recent)
            if label == 'Gradle reuse':
                if old - new < 20:
                    continue
                unit = '%'
            else:
                minimum, unit = (5, '') if label == 'recompilations' else (15, 's')
                if new < max(old * 1.5, old + minimum):
                    continue
            alerts.append(f'{name} {label} median {old:g}{unit} to {new:g}{unit} '
                          f'({len(previous)} prior vs 3 recent, through {samples[-1][0].date()})')
    return comparisons, alerts


def build_health(summaries):
    """Aggregate one machine's selected summaries. Counts only cover measured successful stages."""
    times = collections.defaultdict(list)
    groups = collections.defaultdict(list)
    slots = collections.Counter()
    cargo = collections.Counter()
    gradle = collections.Counter()
    machine = collections.Counter()
    hit_rates = []
    for run in summaries:
        if run.get('finished') is not True or run.get('status') not in ('passed', 'partial'):
            continue
        scope = run.get('scope') or {}
        try:
            stamp = datetime.datetime.fromisoformat(run.get('started_at'))
            stamp = stamp.astimezone(datetime.UTC) if stamp.tzinfo else None
        except (TypeError, ValueError, OverflowError):
            stamp = None
        for check in run.get('checks', []):
            name = check.get('name')
            if not isinstance(name, str) or check.get('kind') not in BUILD_KINDS or check.get('result') != 'PASS':
                continue
            seconds = reuse = build = repeats = None
            if match := re.fullmatch(r'([0-9]{1,10}) s', str(check.get('time'))):
                seconds = int(match[1])
                times[name].append(seconds)
            metrics = check.get('metrics')
            if not isinstance(metrics, dict):
                metrics = {}
            affinity = metrics.get('slot_affinity')
            if type(affinity) is int and affinity in (0, 1):
                slots.update(observations=1, same_owner=affinity)
            duration = metrics.get('cargo_build_seconds')
            if type(duration) in (float, int) and 0 <= duration < 2**63:
                build = duration
                cargo.update(timed_stages=1, build_seconds=duration)
            if counts := _counts(metrics, 'cargo_compilations', 'cargo_recompilations'):
                if counts[1] <= counts[0]:
                    repeats = counts[1]
                    cargo.update(counted_stages=1, compilations=counts[0], recompilations=repeats)
            if counts := _counts(metrics, 'gradle_executed', 'gradle_from_cache', 'gradle_up_to_date'):
                executed, cached, current = counts
                gradle.update(stages=1, executed=executed, from_cache=cached, up_to_date=current)
                if sum(counts) >= 10:
                    reuse = 100 * (cached + current) / sum(counts)
            # Server counters span all jobs. Windows can overlap, so never sum their deltas.
            if counts := _counts(metrics, 'sccache_machine_rust_hits', 'sccache_machine_rust_misses',
                                 'sccache_machine_rust_errors'):
                hits, misses, errors = counts
                machine.update(windows=1, windows_with_errors=int(errors > 0))
                if hits + misses:
                    hit_rates.append(100 * hits / (hits + misses))
            if stamp and isinstance(scope, dict):
                selection = [check.get(k) for k in ('kind', 'coverage', 'items', 'check_only', 'binary', 'features')]
                key = json.dumps([run.get('platform'), scope.get('local'), scope.get('fast'),
                                  scope.get('incremental'), selection])
                groups[name, key].append((stamp, seconds, build, reuse, repeats))

    if slots:
        slots['same_owner_pct'] = round(100 * slots['same_owner'] / slots['observations'], 1)
    if cargo['timed_stages']:
        cargo['build_seconds'] = round(cargo['build_seconds'], 2)
    tasks = gradle['executed'] + gradle['from_cache'] + gradle['up_to_date']
    if tasks:
        gradle['reuse_pct'] = round(100 * (tasks - gradle['executed']) / tasks, 1)
    if hit_rates:
        machine.update(active_windows=len(hit_rates), median_hit_pct=round(median(hit_rates), 1))
    stages = {name: dict(samples=len(values), median_seconds=median(values), total_seconds=sum(values))
              for name, values in sorted(times.items())}
    comparisons, alerts = _trends(groups)
    return dict(stages=stages, slot_affinity=dict(slots), cargo=dict(cargo), gradle=dict(gradle),
                sccache_machine_rust=dict(machine), comparisons=comparisons, alerts=alerts)


def summarize(folder, since, until):
    """Select by UTC run directory so older summaries without timestamps are counted as excluded."""
    start = since.strftime('%Y%m%d')
    stop = until.strftime('%Y%m%d') if until else None
    status = collections.Counter()
    summaries = []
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
        summaries.append(row)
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
                runs_with_wait=waited, stage_wait_seconds=wait_seconds, longest_wait_seconds=longest,
                build_health=build_health(summaries))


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
        health = data['build_health']
        print(f"Build comparisons {health['comparisons']}  alerts {len(health['alerts'])}")
        for alert in health['alerts']:
            print(f"  {alert}")
        print('Durations are sums across runs or stages and can overlap.')
    return 0
