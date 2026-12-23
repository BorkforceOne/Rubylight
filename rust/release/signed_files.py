"""Which signed files a release takes. They are signed before the tag, by the Signing check with `keep`
(signing-check.yml), and go through the Driver update test (driver-update.yml, `signed_run`). The tag's
run signs nothing and logs in nowhere: it takes exactly those files, or stops and says what doesn't fit.

  python rust/release/signed_files.py take --build <run> --commit <sha> --version 8.2.0 --out <folder>
  python rust/release/signed_files.py sums <folder> [--expect <sha256>]

`take` asks GitHub through `gh` and only reads. All of this must fit:
  the build    a green push run of Rubylight Windows on main, of the commit that is released
  the files    kept by a green Signing check of main for that build, whose number is in the artifact's name
  their bytes  the download has GitHub's own digest, and each file the checksum in SHA256SUMS
  the test     a green Driver update test of main, every part of it, on files with this SHA256SUMS; it
               leaves an artifact named after that file's SHA-256
The signatures themselves are checked on Windows afterwards (sign-artifacts.ps1 -Phase CheckSigned).

`sums` checks a folder of signed files against its SHA256SUMS and prints that file's SHA-256.
"""
import argparse, os, pathlib, re, shutil, subprocess, sys, tempfile, zipfile
from driver_update import PARTS, api, sha256

KEPT = 'signed-files-before-release-'  # and the number of the build's run; signing-check.yml
TESTED = 'tested-signed-files-'  # and the SHA-256 of SHA256SUMS; driver-update.yml
WORKFLOWS = '.github/workflows/'


class Refused(Exception):
    """Why files are not taken, for the person who reads the log."""


def sums(folder, version=None):
    """The SHA-256 of a folder's SHA256SUMS, once the folder holds one version's files and nothing else, all as it says."""
    there = {path.name for path in folder.iterdir()}
    found = [match[1] for name in there if (match := re.fullmatch(r'rubylight-setup-(.+)\.exe', name))]
    if len(found) != 1 or (version and found != [version]):
        raise Refused(f'expected one setup of {version or "one version"}, found {", ".join(sorted(there)) or "nothing"}')
    files = [f'rubylight-{found[0]}-windows-x64.zip', f'rubylight-setup-{found[0]}.exe']
    if there != {*files, 'SHA256SUMS'}:
        raise Refused(f'expected {", ".join(files)} and SHA256SUMS, found {", ".join(sorted(there))}')
    listed = (folder / 'SHA256SUMS').read_text(encoding='utf-8').splitlines()
    for name in files:
        if f'{sha256(folder / name)}  {name}' not in listed:
            raise Refused(f'{name} is not what SHA256SUMS says')
    if len(listed) != len(files):
        raise Refused('SHA256SUMS lists other files too')
    return sha256(folder / 'SHA256SUMS')


def green(run, workflow, event):
    """A run's commit, once it is a green one of this repository's main, by that workflow and event."""
    [made] = api(f'actions/runs/{run}', '{path, event, branch: .head_branch, conclusion, sha: .head_sha, '
                 'own: (.repository.id == .head_repository.id)} | tojson')
    wanted = {'path': WORKFLOWS + workflow, 'event': event, 'branch': 'main', 'conclusion': 'success', 'own': True}
    wrong = [f'{key} is {made[key]}, not {value}' for key, value in wanted.items() if made[key] != value]
    if wrong:
        raise Refused(f'run {run} is no green {workflow} run of main: {"; ".join(wrong)}')
    return made['sha']


def artifacts(name):
    # Runs of pull requests can keep artifacts of any name: green() decides whose they are.
    return api(f'actions/artifacts?name={name}', '.artifacts[] | {id, expired, digest, run: .workflow_run.id} | tojson')


def download(artifact, folder):
    """An artifact's files, once the download has the digest GitHub keeps for it."""
    repository = os.environ.get('GITHUB_REPOSITORY', 'RamazanKara/Rubylight')
    packed = folder.with_suffix('.zip')
    with open(packed, 'wb') as out:
        subprocess.run(['gh', 'api', f'repos/{repository}/actions/artifacts/{artifact["id"]}/zip'], stdout=out, check=True, timeout=600)
    if artifact['digest'] != f'sha256:{sha256(packed)}':
        raise Refused(f'the download is not what GitHub keeps: {sha256(packed)} instead of {artifact["digest"]}')
    folder.mkdir()
    with zipfile.ZipFile(packed) as files:
        files.extractall(folder)
    packed.unlink()


def tested(digest, signed_run):
    """The green Driver update test of the files with this SHA256SUMS."""
    why = []
    for run in dict.fromkeys(found['run'] for found in artifacts(TESTED + digest)):
        try:
            green(run, 'driver-update.yml', 'workflow_dispatch')
        except Refused as reason:
            why.append(str(reason))
            continue
        ended = {job['name']: job['conclusion'] for job in api(f'actions/runs/{run}/jobs', '.jobs[] | {name, conclusion} | tojson')}
        missing = [part for part in sorted(PARTS) if ended.get(part) != 'success']
        if not missing:
            return run
        why.append(f'run {run} did not pass {", ".join(missing)}')
    raise Refused(f'no green Driver update test of exactly these files (SHA256SUMS {digest})'
                  f'{": " + "; ".join(why) if why else ""}. Run it on main with signed_run {signed_run}')


def take(build, commit, version, out):
    sha = green(build, 'rust-windows.yml', 'push')
    if sha != commit:
        raise Refused(f'run {build} built {sha}, not {commit}')
    fits, why = [], []
    with tempfile.TemporaryDirectory() as temporary:
        for kept in artifacts(KEPT + str(build)):
            folder = pathlib.Path(temporary) / str(kept['id'])
            try:
                green(kept['run'], 'signing-check.yml', 'workflow_dispatch')
                if kept['expired']:
                    raise Refused('its files are no longer kept')
                download(kept, folder)
                digest = sums(folder, version)
                fits.append((kept['run'], tested(digest, kept['run']), digest, folder))
            except Refused as reason:
                why.append(f'Signing check {kept["run"]}: {reason}')
        for line in why:
            print(line)
        if not fits:
            raise Refused('; '.join(why) or f'no Signing check has kept signed files of build {build}. Run it on main with '
                          'keep, then the Driver update test with its number as signed_run')
        if len(fits) > 1:
            raise Refused(f'Signing checks {" and ".join(str(fit[0]) for fit in fits)} both kept tested files of build {build}: '
                          'delete the artifact that is not meant')
        signed_run, test_run, digest, folder = fits[0]
        shutil.copytree(folder, out)
    print(f'::notice::{version}: build {build} of {commit}, signed by Signing check {signed_run}, '
          f'tested by Driver update test {test_run}, SHA256SUMS {digest}')


def main(arguments=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest='what', required=True)
    command = commands.add_parser('take')
    command.add_argument('--build', type=int, required=True)
    for name in ('--commit', '--version'):
        command.add_argument(name, required=True)
    command.add_argument('--out', type=pathlib.Path, required=True)
    command = commands.add_parser('sums')
    command.add_argument('folder', type=pathlib.Path)
    command.add_argument('--expect')
    args = parser.parse_args(arguments)
    try:
        if args.what == 'take':
            take(args.build, args.commit, args.version, args.out)
        else:
            digest = sums(args.folder)
            if args.expect not in (None, digest):
                raise Refused(f'other signed files than expected: SHA256SUMS {digest} instead of {args.expect}')
            print(digest)
    except Refused as reason:
        print(f'::error::{reason}', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
