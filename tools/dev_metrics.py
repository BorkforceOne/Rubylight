"""Optional measurements for Cargo and Gradle checks. Never used to decide coverage."""
import collections, json, pathlib, re, subprocess

import log_digest


def _gradle(line):
    summary = re.fullmatch(r'(\d{1,9}) actionable tasks?: (.+)', line)
    if not summary:
        return {}
    counts = dict(gradle_executed=0, gradle_from_cache=0, gradle_up_to_date=0)
    seen = set()
    for part in summary[2].split(', '):
        task = re.fullmatch(r'(\d{1,9}) (executed|from cache|up-to-date)', part)
        if not task or task[2] in seen:
            return {}
        seen.add(task[2])
        counts['gradle_' + task[2].replace(' ', '_').replace('-', '_')] = int(task[1])
    return counts if sum(counts.values()) == int(summary[1]) else {}


def log_metrics(log):
    """Sum Cargo's own build times (excluding test execution) and complete Gradle reports."""
    totals = collections.Counter()
    crates = collections.Counter()
    try:
        with log.open(encoding='utf-8', errors='replace') as lines:
            for raw in lines:
                line = log_digest.strip_ansi(raw).strip()
                if line.startswith('Compiling '):
                    if crate := re.match(r'Compiling (\S+ v\d\S*)(?: |$)', line):
                        crates[crate[1]] += 1
                elif line.startswith('Finished '):
                    if done := re.fullmatch(r'Finished .+ target\(s\) in (?:(\d{1,8})m )?(\d{1,8}(?:\.\d+)?)s', line):
                        totals['cargo_build_seconds'] += int(done[1] or 0) * 60 + float(done[2])
                elif ' actionable task' in line:
                    totals.update(_gradle(line))
    except OSError:
        return {}
    if 'cargo_build_seconds' in totals:
        totals['cargo_build_seconds'] = round(totals['cargo_build_seconds'], 2)
    if crates or 'cargo_build_seconds' in totals:
        totals['cargo_compilations'] = crates.total()
        totals['cargo_recompilations'] = crates.total() - len(crates)
    return dict(totals)


def is_sccache_wrapper(value):
    return bool(value) and pathlib.PureWindowsPath(value).stem.lower() == 'sccache'


def _snapshot(wrapper, env):
    try:
        data = json.loads(subprocess.check_output(
            [wrapper, '--show-stats', '--stats-format=json'], env=env, timeout=1,
            stdin=subprocess.DEVNULL, stderr=subprocess.DEVNULL))
        stats = data['stats']
        # With no daemon, --show-stats can succeed with synthetic empty counters.
        if not data.get('effective_cache_mode') and not stats['compile_requests']:
            return None
        values = {'requests': stats['compile_requests']}
        for key in ('hits', 'misses', 'errors'):
            values[key] = stats['cache_' + key]['counts'].get('Rust', 0)
        if all(type(n) is int and n >= 0 for n in values.values()):
            return values
    except (OSError, ValueError, TypeError, KeyError, AttributeError, RecursionError, subprocess.SubprocessError):
        pass
    return None


class CacheWindow:
    """Rust counter changes on the shared machine. Parallel stages may overlap."""
    before = None

    def start(self, env):
        # Wait for the stage to configure its actual wrapper and start its server.
        wrapper = env.get('RUSTC_WRAPPER') or env.get('CARGO_BUILD_RUSTC_WRAPPER')
        if is_sccache_wrapper(wrapper):
            self.wrapper, self.env = wrapper, env
            self.before = _snapshot(wrapper, env)

    def delta(self):
        if self.before is None:
            return {}
        after = _snapshot(self.wrapper, self.env)
        if not after or any(after[k] < n for k, n in self.before.items()):
            return {}
        return {'sccache_machine_rust_' + k: after[k] - n
                for k, n in self.before.items() if k != 'requests'}
