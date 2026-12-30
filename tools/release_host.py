"""Read-only release evidence from Actions. Only signed_files.py take can match the bytes."""
import datetime as dt
import functools
import pathlib
import re
import sys
from concurrent.futures import ThreadPoolExecutor

from release_prep import release_check as _check, run_items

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


def _jobs(get, run):
    jobs = run_items(get, run, 'jobs')
    if jobs is None:
        return None
    return [job for job in jobs if job.get('run_id') == run['id'] and job.get('head_sha') == run['head_sha']
            and job.get('name') and 'conclusion' in job]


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
        jobs = _jobs(get, run)
        if not jobs or not signed_files.BUILT <= {j['name'] for j in jobs if j.get('conclusion') == 'success'}:
            state = 'missing' if jobs is not None else 'unverified'
            continue
        state = _artifact_state(run, run_items(get, run, 'artifacts'), PACKAGES)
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
        if driver_update.tested(_jobs(get, run) or []):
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
        if not driver_update.tested(_jobs(get, run) or []):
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
        items = run_items(get, run, 'artifacts')
        state = _artifact_state(run, items, {kept})
    if state != 'passed':
        return [_check('host_signing', state, f'No confirmed kept artifact for build {build["id"]}', sign, run)]
    artifact = next(item['id'] for item in items if item['name'] == kept)
    signed = _check('host_signing', 'passed', f'Signing check {run["id"]} kept build {build["id"]}',
                    run=run, artifact_id=artifact)
    # The marker names the SHA-256 of SHA256SUMS, not GitHub's digest of the zip.
    # A dispatch on the right commit can still have tested a different set of files.
    tests = _runs(get, 'driver-update', sha)
    test = tests[0] if tests else None
    state = _state(test) if test else ('missing' if tests == [] else 'unverified')
    detail = 'No complete signed driver test confirmed on this commit'
    if state == 'passed':
        jobs = _jobs(get, test)
        artifacts = run_items(get, test, 'artifacts')
        markers = {a['name'] for a in artifacts or []
                   if re.fullmatch(signed_files.TESTED + '[a-f0-9]{64}', a.get('name', ''))}
        state = 'unverified' if jobs is None or artifacts is None else 'missing'
        if len(markers) == 1 and driver_update.PARTS <= {j['name'] for j in jobs or [] if j.get('conclusion') == 'success'}:
            state = _artifact_state(test, artifacts, markers)
            if state == 'passed':
                state = 'manual'
                detail = 'Driver test marker found. Verify the signed bytes, version and SHA256SUMS match.'
                digest = next(iter(markers)).removeprefix(signed_files.TESTED)
                return [signed, _check('signed_driver_update', state, detail, take, test, sha256sums=digest)]
    if state == 'pending':
        action = 'Wait for the signed Driver update test to finish.'
    elif state == 'failed':
        action = 'Stop. Investigate the failed driver test and arrange immediate removal of failed signed files.'
    elif tests == []:
        action = f'Check driver-update.yml for Signing check {run["id"]} (signed_run={run["id"]}) before any dispatch.'
    else:
        action = 'Inspect the signed driver jobs and marker before verifying the signed files.'
    return [signed, _check('signed_driver_update', state, detail, action, test)]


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


def signing_queue(get):
    """Check all workflows sharing the Certum login, including other versions."""
    action = 'Check python3 rust/release/signed_files.py others and the host Signing check queue. Never overlap logins.'
    for repo, workflow in (*signed_files.LOGINS, (REPO, 'signing-check.yml')):
        data = get(repo or REPO, f'actions/workflows/{workflow}/runs?per_page=100')
        runs = data.get('workflow_runs') if isinstance(data, dict) else None
        if not isinstance(runs, list) or not all(isinstance(r, dict) and r.get('id') and r.get('status') for r in runs):
            return _check('signing_queue', 'unverified', f'Cannot inspect {workflow}.', action)
        for run in runs:
            if run.get('status') != 'completed':
                return _check('signing_queue', 'pending', f'{workflow} run {run.get("id")} is still open.',
                              f'Wait for {workflow} run {run.get("id")} to finish. Never overlap logins.')
    return _check('signing_queue', 'passed', 'No active login workflow observed. Recheck before signing.')


def macos_files(version):
    """Optional independent upload from the notarized macOS host workflow."""
    image = f'rubylight-{version}-macos-arm64.dmg'
    return {image, image + '.sha256'}


def published_files(version):
    return {'SHA256SUMS', 'SHA256SUMS-linux', 'rubylight-decky.zip', f'rubylight-setup-{version}.exe',
            f'rubylight-{version}-windows-x64.zip',
            *(f'rubylight-{version}-linux-x86_64.{ext}' for ext in ('deb', 'rpm', 'pkg.tar.zst'))}


def published_reports(version, assets, get, digest):
    """Check the two public reports without copying machine details into the handoff."""
    rows = []
    for name, key, action in (
        ('VALIDATION.json', 'host_validation', 'Get explicit maintainer approval before check.ps1 installs and uploads.'),
        ('REAL-CLIENT.json', 'host_smoke', 'Confirm approval for smoke.ps1 and its upload after the verified install.'),
    ):
        asset = assets.get(name)
        if not asset:
            rows.append(_check(key, 'missing', f'{name} missing.', action))
            continue
        data = None
        if type(asset.get('id')) is int:
            data = get(REPO, f"releases/assets/{asset['id']}")
        if not isinstance(data, dict):
            rows.append(_check(key, 'unverified', f'Cannot read {name}.', f'Inspect the published {name}.'))
            continue
        if key == 'host_validation':
            if not digest:
                rows.append(_check(key, 'unverified', 'Cannot bind the install to the signed candidate.',
                                   'Check the signed artifact, driver test marker and recorded executable SHA-256.'))
                continue
            result = validation(data, version, digest)
            installed = data.get('installation')
            if result['status'] == 'passed' and (
                    data.get('installed') is not True or not isinstance(installed, dict)
                    or installed.get('setup_exit') != 0 or installed.get('reported_version') != version
                    or installed.get('host_sha256') != digest):
                result = _check(key, 'failed', 'Installation evidence does not match the tested host.',
                                'Investigate the published installation report.')
            rows.append(dict(result, id=key))
        else:
            runs = data.get('runs')
            if (data.get('passed') is True and isinstance(runs, list)
                    and all(isinstance(r, dict) and r.get('passed') is True and r.get('host_version') == version
                            and r.get('failures') == [] for r in runs)
                    and {'AV1', 'HEVC'} <= {str(r.get('codec')).upper() for r in runs}):
                rows.append(_check(key, 'passed', 'Real-client runs passed on the published version.'))
            else:
                rows.append(_check(key, 'failed', 'Incomplete, failed or mismatched smoke report.',
                                   'Investigate the published REAL-CLIENT.json.'))
    return rows
