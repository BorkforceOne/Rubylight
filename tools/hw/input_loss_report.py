"""What arrived of a player's input: compares both files of rust/probes' input_loss_probe.

  input_loss_report.py PLAYED.csv WATCHED.csv [--outage FROM TO] [--json OUT]

The two PCs' clocks need not agree. Each kind of input (keys, side buttons, controller buttons) is matched in its
order, since every tap uses the next key or button of its row. Delays are counted from the fastest event of the same
minute, so 0 ms means as fast as the line gets. --outage names the seconds (after the first press played) in which
input could not get through: a tap that began in them may be missing, everything else may not.
A key that is still down STUCK_MS after the player let go counts as stuck, also inside an outage.
"""
import argparse, collections, csv, json, sys

STUCK_MS = 1000
KINDS = ('key', 'mouse', 'pad')


def read(path):
    with open(path, newline='') as f:
        return [dict(t=int(r['unix_us']), kind=r['kind'], code=int(r['code']), down=r['down'] == '1') for r in csv.DictReader(f)]


def presses(rows, kind):
    """Every press as [code, down time, up time or None], in the order of the presses."""
    out, held = [], {}
    for r in rows:
        if r['kind'] != kind:
            continue
        if r['down'] and r['code'] not in held:
            held[r['code']] = press = [r['code'], r['t'], None]
            out.append(press)
        elif not r['down'] and r['code'] in held:
            held.pop(r['code'])[2] = r['t']
    return out


def match(played, watched, offset, window_us):
    """Pairs each played press with the watched one of its code nearest to where the clocks put it."""
    by_code = collections.defaultdict(list)
    for w in watched:
        by_code[w[0]].append(w)
    pairs, used = [], set()
    for p in played:
        near = [w for w in by_code[p[0]] if id(w) not in used and abs(w[1] - p[1] - offset) <= window_us]
        best = min(near, key=lambda w: abs(w[1] - p[1] - offset), default=None)
        if best:
            used.add(id(best))
        pairs.append((p, best))
    return pairs, [w for w in watched if id(w) not in used]


def clock_offset(played, watched):
    """Watched minus played time, to 5 ms. The taps come round again every few seconds, and a shift by
    whole rounds makes nearly as many presses coincide. So the likeliest shifts are gathered 100 ms
    apart, and the one counts that leaves the fewest presses without a partner."""
    shifts, by_code = collections.defaultdict(collections.Counter), collections.defaultdict(list)
    for w in watched:
        by_code[w[0]].append(w[1])
    for p in played[:: max(1, len(played) // 200)]:
        for t in by_code[p[0]]:
            fine = round((t - p[1]) / 5000)
            shifts[fine // 20][fine] += 1
    best = (0, 0)
    for near in sorted(shifts.values(), key=lambda near: -near.total())[:20]:
        offset = near.most_common(1)[0][0] * 5000
        best = max(best, (sum(1 for _, w in match(played, watched, offset, 700_000)[0] if w), offset))
    return best[1]


def percentile(values, share):
    values = sorted(values)
    return round(values[min(len(values) - 1, int(share * len(values)))], 2) if values else None


def report(played, watched, outage=None):
    start = min((r['t'] for r in played), default=0)
    everything = lambda rows: [p for kind in KINDS for p in presses(rows, kind)]
    offset = clock_offset(sorted(everything(played), key=lambda p: p[1]), everything(watched))
    inside = lambda t: outage is not None and outage[0] * 1e6 <= t - start <= outage[1] * 1e6
    result = dict(offset_ms=offset / 1000, kinds={})
    for kind in KINDS:
        mine, theirs = presses(played, kind), presses(watched, kind)
        pairs, extra = match(mine, theirs, offset, 700_000)
        fastest = {}
        for p, w in pairs:
            if w:
                minute = (p[1] - start) // 60_000_000
                fastest[minute] = min(fastest.get(minute, w[1] - p[1]), w[1] - p[1])
        late = [(w[1] - p[1] - fastest[(p[1] - start) // 60_000_000]) / 1000 for p, w in pairs if w and not inside(p[1])]
        stuck = [w for w in theirs if w[2] is None]
        for p, w in pairs:
            if w and w[2] is not None and p[2] is not None and w[2] - p[2] - offset > STUCK_MS * 1000:
                stuck.append(w)
        result['kinds'][kind] = dict(
            played=len(mine), arrived=sum(1 for _, w in pairs if w),
            lost=sum(1 for p, w in pairs if not w and not inside(p[1])),
            lost_in_outage=sum(1 for p, w in pairs if not w and inside(p[1])),
            extra=len(extra), stuck=len(stuck), delay_p50_ms=percentile(late, .5), delay_p99_ms=percentile(late, .99),
            delay_max_ms=percentile(late, 1), lost_at_s=[round((p[1] - start) / 1e6, 1) for p, w in pairs if not w and not inside(p[1])][:20],
            stuck_codes=sorted({w[0] for w in stuck}))
    triggers = [r['code'] for r in watched if r['kind'] == 'trigger']
    result['trigger'] = dict(changes=len(triggers), released=sum(1 for v in triggers[:-1] if v < 96), least=min((v for v in triggers[:-1]), default=None))
    pads = [r for r in watched if r['kind'] == 'pads']
    result['pad_unplugged'] = sum(1 for r in pads[:-1] if not r['down'])
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('played')
    parser.add_argument('watched')
    parser.add_argument('--outage', nargs=2, type=float, metavar=('FROM', 'TO'))
    parser.add_argument('--json')
    args = parser.parse_args()
    result = report(read(args.played), read(args.watched), args.outage)
    if args.json:
        with open(args.json, 'w') as f:
            json.dump(result, f, indent=1)
    print(json.dumps(result, indent=1))
    bad = sum(k['lost'] + k['stuck'] for k in result['kinds'].values())
    return 1 if bad or not all(k['arrived'] for k in result['kinds'].values()) else 0


if __name__ == '__main__':
    sys.exit(main())
