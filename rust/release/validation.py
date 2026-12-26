"""Write VALIDATION.json for a published release from check.ps1's results:
the end-to-end streams, protocol checks, display self-test and install.

usage: validation.py --version V --package DIR --work DIR --out FILE [--scope TEXT] [--seconds N]
                     [--profile {full,fast}] [--real-client FILE] [--installed] [--stream CASE] [--retried CASE] [--skipped CASE]
"""
import argparse, datetime, hashlib, json, pathlib, re
from e2e_result import RELEASE_MATRIX as matrix, release_protocol_passed, release_stream_problem

parser = argparse.ArgumentParser()
parser.add_argument('--version', required=True)
parser.add_argument('--package', required=True, type=pathlib.Path)
parser.add_argument('--work', required=True, type=pathlib.Path)
parser.add_argument('--out', required=True, type=pathlib.Path)
parser.add_argument('--scope', default='')
parser.add_argument('--seconds', type=int, help='how long the host check took')
parser.add_argument('--profile', choices=('full', 'fast'), default='full',
                    help='validation matrix profile run by check.ps1')
parser.add_argument('--real-client', type=pathlib.Path, help="the laptop's smoke.ps1 result")
parser.add_argument('--installed', action='store_true')
# Stream cases left out on purpose (check.ps1 -SkipStreams); recorded, never silent.
parser.add_argument('--skipped', action='append', default=[], type=str.lower)
parser.add_argument('--stream', action='append', help='case completed by this invocation')
parser.add_argument('--retried', action='append', default=[], help='case with a first-attempt report from this invocation')
args = parser.parse_args()
work, version = args.work, args.version


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


# check.ps1 supplies only the attempts it ran. For a standalone invocation
# the default is the standard matrix, never every directory in the workspace.
fast_matrix = ('h264', 'hevc', 'av1', 'hevc-recovery', 'pyrowave')
profile_skipped = set(matrix) - set(fast_matrix) if args.profile == 'fast' else set()
skipped = set(args.skipped) | profile_skipped
selected = set(args.stream or (fast_matrix if args.profile == 'fast' else matrix)) - skipped
if (selected | skipped) - set(matrix) or set(args.retried) - selected:
    parser.error('unknown stream case or retry outside the current run')
streams = []
for name in matrix:
    if name not in selected:
        continue
    path = work / f'e2e-{name}' / 'result.json'
    if not path.is_file():
        continue
    stream = json.loads(path.read_text())
    if stream.get('case') != name:
        raise SystemExit(f'Wrong stream case in {path}')
    if name in args.retried:
        failed = json.loads((work / f'e2e-{name}-failed' / 'result.json').read_text())
        if failed.get('case') != name or failed.get('passed') is not False:
            raise SystemExit(f'Invalid first attempt for {name}')
        stream['first_attempt_failed'] = failed
    streams.append(stream)
# A case faster than the captured display refreshes (hevc-120 on a 60 Hz monitor).
display_skips = [s for s in streams if s.get('skipped')]
streams = [s for s in streams if not s.get('skipped')]
if problem := release_stream_problem(streams, display_skips, skipped):
    raise SystemExit(problem)
protocol = json.loads((work / 'protocol' / 'result.json').read_text())
host_sha256 = sha(args.package / 'butterpollo.exe')
if not release_protocol_passed(protocol, version, host_sha256):
    raise SystemExit('Missing, failed or mismatched pairing and launch checks for the packaged host')
virtual_cases = [s.get('case') or s['codec'] for s in streams if s.get('virtual_display')]
capture = ('WGC captured a virtual display for ' + ', '.join(virtual_cases) + ' and the physical desktop for the other cases.'
           if virtual_cases else 'WGC captured the physical desktop without display mode or HDR changes.')
validation = dict(
    version=version, profile=args.profile, host_sha256=host_sha256,
    checked_at_utc=datetime.datetime.now(datetime.timezone.utc).isoformat(),
    end_to_end=dict(
        scope='The independent moonlight-common-c client pairs with the isolated packaged host over loopback '
              'using a PIN, launches over encrypted RTSP and decodes video and audio. ' + capture,
        streams=streams, protocol_checks=protocol['checks'], skipped_streams=sorted(skipped),
        skipped_for_display=[dict(case=s['case'], reason=s['skipped']) for s in display_skips]),
    installed=args.installed, check_seconds=args.seconds,
    real_client=json.loads(args.real_client.read_text(encoding='utf-8-sig')) if args.real_client else 'skipped')
if args.installed:
    installed = json.loads((work / 'elevated' / 'installed.json').read_text(encoding='utf-8-sig'))
    expected_version = re.sub(r'-rc\.\d+$', '', version) if str(installed.get('setup', '')).startswith('rubylight-rc-setup-') else version
    assert installed['setup_exit'] == 0 and installed['reported_version'] == expected_version, installed
    assert installed['host_sha256'] == host_sha256, 'the installed host is not this release'
    validation['installation'] = installed
    self_test = work / 'elevated' / 'display-self-test.json'
    if self_test.exists():
        validation['display_self_test'] = json.loads(self_test.read_text(encoding='utf-8-sig'))
if args.scope:
    validation['hardware_scope'] = args.scope
args.out.write_text(json.dumps(validation, indent=2) + '\n', encoding='utf-8')
real = validation['real_client']
print(f'{version} ({args.profile}): {len(streams)} streams, protocol checks and {"install" if args.installed else "no install"} passed; '
      f'real-client smoke test {"skipped" if real == "skipped" else "passed" if real["passed"] else "FAILED"}')
