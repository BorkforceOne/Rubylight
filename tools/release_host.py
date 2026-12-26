"""Read-only release evidence from Actions. Only signed_files.py take can match the bytes."""
import datetime as dt
import functools
import pathlib
import re
import sys
from concurrent.futures import ThreadPoolExecutor

# These scripts use sibling imports and own the package names and complete driver matrix.
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1] / 'rust/release'))
try:
    import driver_update
    import e2e_result
    import signed_files
finally:
    sys.path.pop(0)

REPO = 'RamazanKara/Rubylight'
PACKAGES = {signed_files.PACKAGE, 'rubylight-linux-x86_64'}


def _check(name, status, detail, action='', run=None):
    row = dict(id=name, status=status, detail=detail)
    if status != 'passed':
        row['next'] = action
    if run:
        row['url'] = f'https://github.com/{REPO}/actions/runs/{run["id"]}'
    return row


def _runs(get, workflow, sha):
    query = f'head_sha={sha}' if sha else 'status=success'
    data = get(REPO, f'actions/workflows/{workflow}.yml/runs?{query}&per_page=100')
    if not data or not isinstance(data.get('workflow_runs'), list):
        return None
    # A fork can have its own main, and pull requests can change the workflow.
    return [run for run in data['workflow_runs']
            if run.get('id') and (not sha or run.get('head_sha') == sha)
            and run.get('path') == f'.github/workflows/{workflow}.yml'
            and (run.get('head_repository') or {}).get('full_name') == REPO
            and run.get('event') in ('push', 'workflow_dispatch')
            and (workflow == 'rust-windows' or
                 (run['event'] == 'workflow_dispatch' and run.get('head_branch') == 'main'))]


def _items(get, run, kind):
    page = get(REPO, f'actions/runs/{run["id"]}/{kind}?per_page=100')
    items = (page or {}).get(kind)
    if items is None or page.get('total_count', len(items)) != len(items):
        return None
    if kind == 'jobs':
        return [job for job in items if job.get('run_id') == run['id'] and job.get('head_sha') == run['head_sha']
                and job.get('name') and 'conclusion' in job]
    return items


def _state(run):
    if run.get('status') != 'completed':
        return 'pending'
    return 'passed' if run.get('conclusion') == 'success' else 'failed'


def _artifact_state(run, artifacts, names):
    if artifacts is None:
        return 'unverified'
    found = [item for item in artifacts if item.get('name') in names]
    if {item['name'] for item in found} != names:
        return 'missing'
    if len(found) != len(names):
        return 'unverified'
    for item in found:
        source = item.get('workflow_run') or {}
        if source.get('id') != run['id'] or source.get('head_sha') != run['head_sha']:
            return 'stale'
        try:
            if item.get('expired') or dt.datetime.fromisoformat(item['expires_at']) <= dt.datetime.now(dt.timezone.utc):
                return 'expired'
        except (KeyError, ValueError, TypeError):
            return 'unverified'
        if item.get('expired') is not False or not item.get('size_in_bytes') or not item.get('id'):
            return 'unverified'
    return 'passed'


def _build(get, runs, sha):
    action = f'Check python3 rust/release/signed_files.py build --commit {sha}'
    main = [run for run in runs or [] if run.get('head_branch') == 'main']
    if not main:
        return _check('host_build', 'unverified' if runs is None else 'missing',
                      'No confirmed main build for this commit', action), None
    pushed = next((r for r in main if r['event'] == 'push'), None)
    if pushed and (_state(pushed) == 'pending' or pushed.get('conclusion') in signed_files.RED):
        return _check('host_build', _state(pushed), 'Main push has not passed', action, pushed), None
    builds = []
    state = _state(main[0])
    for run in main:
        if _state(run) != 'passed':
            continue
        jobs = _items(get, run, 'jobs')
        if not jobs or not signed_files.BUILT <= {j['name'] for j in jobs if j.get('conclusion') == 'success'}:
            state = 'missing' if jobs is not None else 'unverified'
            continue
        state = _artifact_state(run, _items(get, run, 'artifacts'), PACKAGES)
        if state == 'passed':
            builds.append(run)
    if len(builds) > 1:
        return _check('host_build', 'manual', 'Several builds qualify. Identify the one signed.', action), None
    if not builds:
        return _check('host_build', state, 'Main build, install jobs or packages incomplete', action, main[0]), None
    run = builds[0]
    return _check('host_build', 'passed', f'Build {run["id"]} has Windows and Linux packages', run=run), run


def _drivers(get, runs, sha):
    action = f'Check python3 rust/release/driver_update.py passed {sha}'
    for run in [r for r in runs or [] if _state(r) == 'passed'][:20]:
        if driver_update.tested(_items(get, run, 'jobs') or []):
            return _check('driver_update', 'passed', 'Every driver update job passed on this commit', run=run)
    # A comparison is equivalent to driver_update.py's two-tree diff only for
    # an ancestor. GitHub caps changed files at 300 and can collapse renames.
    recent = _runs(get, 'rust-windows', None) if runs is not None else []
    candidates = [r for r in (recent or [])[:20] if r.get('head_sha') != sha and
                  (r.get('event') == 'workflow_dispatch' or (r.get('head_branch') or '').startswith('wip/'))]
    for run in candidates[:4]:
        base = run.get('head_sha')
        if not re.fullmatch('[a-f0-9]{40}', base or '') or _state(run) != 'passed':
            continue
        if not driver_update.tested(_items(get, run, 'jobs') or []):
            continue
        diff = get(REPO, f'compare/{base}...{sha}') or {}
        files = diff.get('files')
        if (diff.get('status') != 'ahead' or (diff.get('merge_base_commit') or {}).get('sha') != base
                or files is None or len(files) >= 300):
            continue
        if any(not f.get('filename') or (f.get('status') == 'renamed' and not f.get('previous_filename')) for f in files):
            continue
        if not driver_update.watched(path for f in files for path in (f['filename'], f.get('previous_filename', ''))):
            return _check('driver_update', 'passed', f'Driver matrix passed on {base[:12]} with unchanged inputs', run=run)
    return _check('driver_update', 'manual' if runs is not None else 'unverified',
                  'No matching driver matrix confirmed. Check for identical inputs.', action)


def _signed(get, build, sha, version):
    take = f'Run python3 rust/release/signed_files.py take --commit {sha} --version {version} --out <new-folder>'
    sign = 'Review the Signing check and its login result before any further signing.'
    if not build:
        return [_check('host_signing', 'unverified', 'No single build to match against signed files',
                       'Resolve the host build first.')]
    runs = _runs(get, 'signing-check', sha)
    if not runs:
        return [_check('host_signing', 'unverified' if runs is None else 'missing',
                       'No Signing check confirmed on this commit', sign)]
    run = runs[0]
    state = _state(run)
    if state == 'passed':
        kept = signed_files.KEPT + str(build['id'])
        items = _items(get, run, 'artifacts')
        state = _artifact_state(run, items, {kept})
    if state != 'passed':
        return [_check('host_signing', state, f'No confirmed kept artifact for build {build["id"]}', sign, run)]
    results = [_check('host_signing', 'passed', f'Signing check {run["id"]} kept build {build["id"]}', run=run)]
    results[0]['artifact_id'] = next(item['id'] for item in items if item['name'] == kept)
    # The marker names the SHA-256 of SHA256SUMS, not GitHub's digest of the zip.
    # A dispatch on the right commit can still have tested a different set of files.
    tests = _runs(get, 'driver-update', sha)
    test = tests[0] if tests else None
    state = _state(test) if test else ('missing' if tests == [] else 'unverified')
    detail = 'No complete signed driver test confirmed on this commit'
    if state == 'passed':
        jobs = _items(get, test, 'jobs')
        artifacts = _items(get, test, 'artifacts')
        markers = {a['name'] for a in artifacts or []
                   if re.fullmatch(signed_files.TESTED + '[a-f0-9]{64}', a.get('name', ''))}
        state = 'unverified' if jobs is None or artifacts is None else 'missing'
        if len(markers) == 1 and driver_update.PARTS <= {j['name'] for j in jobs or [] if j.get('conclusion') == 'success'}:
            state = _artifact_state(test, artifacts, markers)
            if state == 'passed':
                state = 'manual'
                detail = 'Driver test marker found. Verify the signed bytes, version and SHA256SUMS match.'
    results.append(_check('signed_driver_update', state, detail, take, test))
    if state == 'manual':
        results[-1]['sha256sums'] = markers.pop().removeprefix(signed_files.TESTED)
    return results


def inspect(host_sha, version, get):
    """Report what exact-commit metadata can show. No downloads, dispatches or signing."""
    if not re.fullmatch('[a-f0-9]{40}', host_sha or ''):
        return {'checks': [_check('host_build', 'unverified', 'No full host commit', 'Identify the release commit.')]}
    get = functools.cache(get)
    runs = _runs(get, 'rust-windows', host_sha)
    build_check, build = _build(get, runs, host_sha)
    # Finish the build first so the driver search reuses its jobs. Signing
    # depends on the selected build, but never on the driver search.
    with ThreadPoolExecutor(max_workers=1) as pool:
        drivers = pool.submit(_drivers, get, runs, host_sha)
        signed = _signed(get, build, host_sha, version)
        return {'checks': [build_check, drivers.result(), *signed]}


def validation(data, version, digest):
    """Recheck the full report against the independently recorded packaged executable."""
    action = 'Check the full isolated validation report and the tested executable digest.'
    if not data or not isinstance(digest, str) or not re.fullmatch('[a-f0-9]{64}', digest):
        return _check('hardware', 'missing', 'Need a full report and host SHA-256.', action)
    if data.get('version') != version or data.get('host_sha256') != digest:
        return _check('hardware', 'stale', 'Report version or packaged host changed.', action)
    real = data.get('real_client')
    if real != 'skipped' and (not isinstance(real, dict) or real.get('passed') is not True):
        return _check('hardware', 'failed', 'Real-client result failed or incomplete.', action)
    tests = data.get('end_to_end')
    if isinstance(tests, dict) and data.get('profile') == 'full':
        streams = tests.get('streams')
        try:
            if (isinstance(streams, list) and len(streams) == len(e2e_result.RELEASE_MATRIX)
                    and all(isinstance(s, dict) and not s.get('skipped') for s in streams)
                    and tests.get('skipped_streams') == [] and tests.get('skipped_for_display') == []
                    and not e2e_result.release_stream_problem(streams, [], set())
                    and e2e_result.protocol_passed(tests.get('protocol_checks'), completed=True,
                                                   workstations=int(version.split('.')[0]) >= 8)):
                return _check('hardware', 'passed', 'Full stream matrix and protocol checks match the recorded host.')
        except (KeyError, TypeError):
            pass  # An incomplete report cannot establish that the package passed.
    return _check('hardware', 'unverified', 'Fast, incomplete, skipped or failed validation.', action)
