"""Find a first test for a topic and show the checks selected by the actual change."""
import argparse, collections, dataclasses, json, pathlib, re, shlex, subprocess, sys

import code_map, dev


# These are reading suggestions only. dev.plan owns all check selection.
SKILLS = {
    'add-native-endpoint': r'native[ /_-]?api|native endpoint',
    'add-control-message': r'control[ /_-]+message|stream/control|protocol/core/src/ids',
    'add-setting': r'settings?|preferences',
    'check-nvenc': r'nvenc|nvapi|nvidia|cuda|ngx',
    'nightjar-parity': r'client/app|desktop-ui|nightjar|android',
    'visual-ux-review': r'ui|svelte|www|rust/web',
    'isolated-e2e': r'stream(?:ing)?|pacing|latency|encoder|decoder',
    'device-checks': r'windows|android|hardware|gamepad|input',
    'mcp-e2e': r'mcp',
    'release-prep': r'release|signing',
}


def skills(topic, paths, root):
    hints = []
    context = '\n'.join([topic, *paths])
    for name, pattern in SKILLS.items():
        path = f'{code_map.SKILLS_DIR}/{name}/SKILL.md'
        match = re.search(r'(?<![a-z])(?:' + pattern + r')(?![a-z])', context, re.I)
        if match and (root / path).is_file():
            hints.append({'path': path, 'reason': match[0]})
    return hints


def search(topic, root):
    """Shortlist by path and header, then use find's deeper ranking on those files only."""
    rows = code_map.index([], root)
    corpus = {path: collections.Counter(code_map.words(f'{path} {summary}'))
              for path, _, _, summary in rows}
    shortlist = [path for _, path in code_map.rank(topic, corpus)[:40]]
    if not shortlist:
        return []
    ranked = [path for _, path in code_map.find(topic, shortlist, root)[:20]]
    # Break close matches using the path and header ranking. A multi-word
    # name in the question ("focus ring") is a better lead than a single
    # incidental word ("direct" in a question about direct audio).
    ranked[:3] = sorted(ranked[:3], key=lambda p: p not in shortlist[:2])
    phrase = ' '.join(code_map.words(topic))

    def named(path):
        words = code_map.words(pathlib.PurePosixPath(path).stem)
        return len(words) >= 2 and f" {' '.join(words)} " in f' {phrase} '

    ranked.sort(key=lambda path: not named(path))
    ranked.sort(key=lambda path: phrase not in ' '.join(code_map.words(path)))
    # Platform names in a question can refer to a tree, not just its comments.
    words = set(re.findall('[a-z]+', topic.lower()))
    for name, prefix in [('tools', 'tools/'), ('nightjar', 'client/'), ('desktop', 'client/protocol/desktop'),
                         ('windows', 'rust/windows/'), ('android', 'client/app/')]:
        if name in words:
            ranked.sort(key=lambda path: not path.startswith(prefix))
    matches = ranked[:5]
    test = next((p for p in ranked[:10] if code_map.TEST_FILE.search(p)), None)
    if test and test not in matches:
        matches.append(test)
    return matches


def related(path, exclude, root):
    """Like code_map.py with, favouring the other side of a shared change."""
    try:
        history = code_map.log('6 months ago', [path], full=True, root=root)
    except subprocess.CalledProcessError:
        return []  # Explicit files can be planned without a Git history.
    total, rows = code_map.together(history, path)
    rows = [(n, p) for n, _, p in rows if p not in exclude and code_map.ours(p) and (root / p).is_file()]
    stem = pathlib.PurePosixPath(path).stem.lower()
    rows.sort(key=lambda row: (-row[0], stem not in row[1].lower(), row[1]))
    if path.startswith(('client/', 'rust/')):
        other = 'rust/' if path.startswith('client/') else 'client/'
        peer = next((row for row in rows if row[1].startswith(other)), None)
        if peer and peer not in rows[:2]:
            rows.insert(1, peer)
    return [{'path': p, 'reason': f'changed with {path} in {n}/{total} recent commits'} for n, p in rows[:2]]


def command(*args):
    # Commands run from the root, in a POSIX shell or Windows PowerShell.
    if sys.platform == 'win32':
        return 'python ' + ' '.join(a if re.fullmatch(r'[\w./-]+', a) else "'" + a.replace("'", "''") + "'"
                                    for a in args)
    return shlex.join(['python3', *args])


def first_check(path, checks, root):
    """Prefer a test of the source's own package over a build of all its dependants."""
    client = any(c.kind == 'client' for c in checks)
    if client or any(c.kind == 'host' for c in checks):
        members, _ = dev.workspace(root, dev.CLIENT_WORKSPACE if client else '.')
        owner = dev.owner(path, members)
        package = members[owner][0] if owner else None
        check = next((c for c in checks if package in c.items), None)
        if check:
            if check.skip:
                return command('tools/dev.py', 'wincheck', '-p', package), 'Windows compile and lint only'
            args = ['--client'] if client else []
            args += ['--', 'test', '--locked', '-p', package]
            if check.binary:
                args += ['--bin', check.binary]
            if check.features:
                args += ['--features', ','.join(check.features)]
            return command('tools/dev.py', 'cargo', *args), f'test the owning crate {package}'
    for check in checks:
        if check.kind == 'service':
            manifest = ['--manifest-path', f'{dev.SERVICE_WORKSPACE}/Cargo.toml']
            if check.skip:
                return command('tools/dev.py', 'wincheck', *manifest), 'Windows compile and lint only'
            return command('tools/dev.py', 'cargo', '--', 'test', '--locked', *manifest), 'test the Windows service'
        if check.kind in ('tools', 'python') and not check.skip:
            folder = 'tools' if check.kind == 'tools' else 'rust/release'
            suites = dev.tool_suites(root) if check.items == ['tools/test_*.py'] else check.items
            source = pathlib.PurePosixPath(path)
            preferred = source.name if source.name.startswith('test_') else f'test_{source.stem}.py'
            suite = preferred if preferred in suites else suites[0] if len(suites) == 1 else None
            if suite:
                return command('tools/dev.py', 'test-suite', folder, '--pattern', suite), f'{check.name} for {path}'
    if any(not c.skip or c.name == 'app' for c in checks):
        why = 'after Android SDK setup' if any(c.name == 'app' and c.skip for c in checks) else f'checks for {path}'
        return command('tools/dev.py', 'check', '--local', '--paths', path), why
    return '', ''


def prerequisites(checks, first, root):
    kinds = {c.kind for c in checks}
    needs = ['Python 3.11+ and Git']
    if kinds & {'tools', 'python'}:
        needs.append('tools/requirements-test.txt')
    if kinds & {'host', 'service', 'interop', 'client', 'gradle'}:
        needs.append('Rust via rustup (rust-toolchain.toml)')
    crates = {crate for c in checks if c.kind == 'client' for crate in c.items + c.check_only}
    if any(crate.startswith('nightjar-desktop') for crate in crates):
        needs.append('desktop dependencies (client/protocol/desktop/README.md)')
    if sys.platform.startswith('linux') and crates & {'nightjar-desktop', 'nightjar-desktop-media'}:
        sdl = 'client/protocol/vendor/sdl3-src/SDL'
        if not (root / sdl / 'CMakeLists.txt').is_file():
            needs.append(f'Linux desktop checks need SDL. Run git submodule update --init --depth 1 {sdl}')
    if ' wincheck ' in first:
        needs.append('libclang for wincheck')
    if 'gradle' in kinds:
        needs.append('JDK 21 and Android SDK/NDK (client/docs/building.md)')
    if 'driver' in kinds:
        needs.append('Windows Driver Kit (rust/build.ps1)')
    if kinds & {'web', 'client_scripts', 'decky'}:
        needs.append('Node.js and npm')
    if any(c.skip.startswith('windows-only') for c in checks):
        needs.append('Windows for skipped checks (docs/building.md)')
    return needs


def scope(paths, reason, root):
    checks, unchecked = dev.plan(paths, root, local=True)
    unknown = set(unchecked)
    covered = [p for p in paths if p not in unknown]
    focus = next((p for p in covered if code_map.ours(p)), next(iter(covered), None))
    focused = dev.plan([focus], root, local=True)[0] if focus and len(paths) > 1 else checks
    first, why = first_check(focus, focused, root) if focus else ('', '')
    return dict(paths=paths, reason=reason, first_command=first, first_reason=why,
                local=[dataclasses.asdict(c) for c in checks if not c.skip],
                skipped=[dataclasses.asdict(c) for c in checks if c.skip],
                unchecked=unchecked, prerequisites=prerequisites(checks, first, root) if checks else [])


def plan(topic, base, paths, root):
    if paths is None:
        merge_base, files = dev.changed(base, root)
        reason = f'diff against {base} at {merge_base[:9]} and untracked files'
    else:
        files = dev.explicit_paths(paths, root)
        reason = 'explicit --paths'
    required = scope(files, reason, root)
    matches = search(topic, root) if topic else []
    suggested = None
    for path in matches:
        candidate = scope([path], f'topic "{topic}"', root)
        if not suggested:
            suggested = candidate
        if any(c['name'] not in ('arch-check', 'generated-docs', 'app-uncovered')
               for c in candidate['local'] + candidate['skipped']):
            suggested = candidate
            break
    focus = suggested['paths'] if suggested else []
    files_to_read = [{'path': p, 'reason': 'topic match'} for p in matches]
    target = next((p for p in focus + files if code_map.ours(p)), None)
    if target:
        files_to_read.extend(related(target, set(files + matches), root))
    return dict(topic=topic, required=required, suggested=suggested,
                files=files_to_read, skills=skills(topic, files + focus, root))


def brief(items):
    return ', '.join(items[:4]) + (f' (+{len(items) - 4} more)' if len(items) > 4 else '')


def show(result):
    for title, scope in [('Required', result['required']), ('Suggested', result['suggested'])]:
        if not scope:
            continue
        print(f"{title} ({scope['reason']})  {brief(scope['paths']) or '(no files)'}")
        if scope['first_command']:
            print(f"  First ({scope['first_reason']})\n    {scope['first_command']}")
        for row in scope['local']:
            check = dev.Check(**row)
            detail = check.describe() if len(check.items) <= 4 else brief(check.items)
            print(f'  Local  {check.name}  {detail}')
            if check.check_only:
                print(f'         compile only  {brief(check.check_only)}')
        for check in scope['skipped']:
            print(f"  Skipped here  {check['name']}  {check['skip']}")
            if check['name'] == 'app' and check['items']:
                print('         tests  ' + brief(check['items']))
        if scope['unchecked']:
            print('  No check  ' + brief(scope['unchecked']))
        if scope['prerequisites']:
            print('  Needs  ' + ', '.join(scope['prerequisites']))
    if result['topic'] and not result['suggested']:
        print('No code match for the topic.')
    for label, rows in [('Read', result['files']), ('Skill', result['skills'])]:
        for row in rows:
            print(f"{label}  {row['path']}  ({row['reason']})")


def main(argv):
    parser = argparse.ArgumentParser(prog='dev.py plan', description=__doc__)
    parser.add_argument('topic', nargs='*', help='words for advisory file and test suggestions')
    parser.add_argument('--base', default='origin/main', help='diff against the merge base with this ref')
    parser.add_argument('--paths', nargs='*', help='use these files or directories instead of the diff')
    parser.add_argument('--json', action='store_true', help='print the plan as JSON')
    args = parser.parse_args(argv)
    result = plan(' '.join(args.topic), args.base, args.paths, dev.ROOT)
    if args.json:
        print(json.dumps(result, indent=2))
    else:
        show(result)
    return 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
