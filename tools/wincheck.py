"""`dev.py wincheck`: whether the Windows code of the host compiles and Clippy is quiet, on Linux or a Mac.

usage: python3 tools/dev.py wincheck [cargo clippy arguments] [-- lint flags]

Without arguments it checks what `rust/build.ps1 -Stage Lint` checks: the workspace and the Windows
service with all their targets, tests included, and `-D warnings`. With arguments, only what they name,
such as `-p butterpollo-host`.

It checks and builds nothing: no test runs, and C code, resources and shaders are left out. Clippy never
links, so empty stand-ins replace the compiler, windres and linker of Windows (wincheck_standin.py) and
the shaders; bindgen reads the vendored headers with rust/windows/abi/include/check for the Windows SDK.
rust/windows/abi/build_shaders.rs refuses these stand-ins for release builds and rust/build.ps1 for packages.
Needs libclang (Linux: libclang-dev; Mac: Xcode's tools).
"""
import hashlib, io, os, pathlib, re, shutil, subprocess, sys, tarfile, tempfile, time, urllib.request

import build_lock, dev, dev_cargo


TARGET = 'x86_64-pc-windows-gnu'
STANDIN = 'tools/wincheck_standin.py'
# The pinned PyroWave's header: Nightjar for Android has it in the repository.
PYROWAVE = 'client/app/src/main/jni/pyrowave-renderer/prebuilt'
# Names the pinned Vulkan headers and their SHA-256 for Nightjar's Linux builds too.
VULKAN_PIN = 'client/protocol/desktop-media/ffmpeg-deps-linux.sh'
VULKAN_URL = 'https://github.com/KhronosGroup/Vulkan-Headers/archive/refs/tags/vulkan-sdk-{}.0.tar.gz'
# A program or another target is not what this command can make.
REFUSED = ('-r', '--release', '--profile', '--target', '--target-dir', '--fix')
PACKAGES = ('-p', '--package', '--workspace', '--all', '--manifest-path')
TARGETS = ('--all-targets', '--lib', '--bins', '--bin', '--tests', '--test', '--examples', '--example',
           '--benches', '--bench')


def names(args, options):
    """Whether args hold one of options, also as --option=value or -pvalue."""
    return any(arg == option or arg.startswith(f'{option}=')
               or (len(option) == 2 and arg.startswith(option) and not arg.startswith('--'))
               for arg in args for option in options)


def commands(argv):
    """The Cargo commands for this command's arguments."""
    split = argv.index('--') if '--' in argv else len(argv)
    chosen, lints = list(argv[:split]), list(argv[split + 1:]) or ['-D', 'warnings']
    if names(chosen, REFUSED):
        raise ValueError(f'wincheck only checks the debug profile for {TARGET}: leave out {", ".join(REFUSED)}')

    def clippy(args):
        extra = [] if names(args, TARGETS) else ['--all-targets']
        return ['clippy', *args, *extra, '--keep-going', '--locked', '--target', TARGET, '--', *lints]

    if names(chosen, PACKAGES):
        return [clippy(chosen)]
    return [clippy(['--workspace', *chosen]),
            clippy(['--manifest-path', f'{dev.SERVICE_WORKSPACE}/Cargo.toml', *chosen])]


def vulkan_pin(root):
    text = (pathlib.Path(root) / VULKAN_PIN).read_text(encoding='utf-8')
    return tuple(re.search(rf'^vulkan_{key}=(\S+)$', text, re.M).group(1) for key in ('version', 'sha256'))


def download(url):
    for attempt in range(4):
        try:
            with urllib.request.urlopen(url, timeout=60) as response:
                return response.read()
        except OSError:
            if attempt == 3:
                raise
            time.sleep(2 ** attempt)


def vulkan_include(root, cache=None, fetch=download):
    """The include folder of the pinned Vulkan headers, downloaded once for all checkouts."""
    version, sha256 = vulkan_pin(root)
    folder = pathlib.Path(cache or build_lock.lock_directory() / 'sdk') / f'vulkan-headers-{version}-{sha256[:8]}'
    if (folder / 'include/vulkan/vulkan.h').is_file():
        return folder / 'include'
    print(f'wincheck: downloads the Vulkan headers {version} once', file=sys.stderr, flush=True)
    data = fetch(VULKAN_URL.format(version))
    if hashlib.sha256(data).hexdigest() != sha256:
        raise RuntimeError(f'the Vulkan headers {version} do not have the SHA-256 {VULKAN_PIN} names')
    folder.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=folder.parent) as made:
        with tarfile.open(fileobj=io.BytesIO(data)) as archive:
            archive.extractall(made, filter='data')
        (unpacked,) = pathlib.Path(made).iterdir()
        try:
            unpacked.rename(folder)
        except OSError:  # another run was faster
            if not (folder / 'include/vulkan/vulkan.h').is_file():
                raise
    return folder / 'include'


def environment(root, vulkan):
    """What the build scripts see: the stand-ins, and headers for bindgen."""
    root = pathlib.Path(root)
    standin, key = str(root / STANDIN), TARGET.replace('-', '_')
    return {
        **{f'{tool}_{key}': standin for tool in ('CC', 'CXX', 'AR', 'RC')},
        f'CARGO_TARGET_{key.upper()}_LINKER': standin,
        'AWS_LC_SYS_CMAKE_BUILDER': '0',
        'AWS_LC_SYS_PREBUILT_NASM': '1',
        'BUTTERPOLLO_SHADER_PLACEHOLDERS': '1',
        'BUTTERPOLLO_PYROWAVE_ROOT': str(root / PYROWAVE),
        'BUTTERPOLLO_VULKAN_INCLUDE': str(vulkan),
        # sccache would look for a real compiler behind the stand-in, and Cargo's default
        # incremental cache only bloats this shared check-only target dir across worktrees.
        'RUBYLIGHT_NO_SCCACHE': '1',
        'CARGO_INCREMENTAL': '0',
    }


def add_target(root, target=TARGET):
    """Install Rust's standard library for the target when the pinned toolchain lacks it."""
    env = {**os.environ, 'RUSTUP_TOOLCHAIN': dev.pinned_toolchain_channel(root)}
    found = subprocess.run(['rustc', '--print', 'target-libdir', '--target', target], env=env, cwd=root,
                           capture_output=True, text=True)
    if found.returncode == 0 and pathlib.Path(found.stdout.strip()).is_dir():
        return
    if not shutil.which('rustup'):
        raise RuntimeError(f'Rust has no standard library for {target} here, and rustup is missing to add it')
    print(f'adds the Rust target {target}', file=sys.stderr, flush=True)
    subprocess.run(['rustup', 'target', 'add', target], env=env, cwd=root, check=True)


def drop_wrappers():
    for name in ('RUSTC_WRAPPER', 'CARGO_BUILD_RUSTC_WRAPPER', 'RUSTFLAGS', 'CARGO_ENCODED_RUSTFLAGS'):
        os.environ.pop(name, None)


def main(argv, root=None):
    root = pathlib.Path(root or dev.ROOT).resolve()
    if argv[:1] in (['-h'], ['--help']):
        print(__doc__)
        return 0
    if os.name == 'nt':
        print('wincheck is for Linux and Macs; here Clippy checks the real thing: '
              'python tools/dev.py cargo -- clippy --workspace --all-targets', file=sys.stderr)
        return 2
    try:
        todo = commands(argv)
        add_target(root)
        os.environ.update(environment(root, vulkan_include(root)))
    except (OSError, ValueError, RuntimeError, subprocess.CalledProcessError) as error:
        print(f'wincheck: {error}', file=sys.stderr)
        return 2
    drop_wrappers()
    # A folder of its own: what was built with stand-ins never meets a real build.
    target = build_lock.pool_directory() / 'wincheck'
    codes = [dev_cargo.main(['--target-dir', str(target), '--label', f'wincheck {root}', '--', *command], root)
             for command in todo]
    failed = next((code for code in codes if code), 0)
    print(f'wincheck: the Windows code {"has errors" if failed else "compiles"}. '
          'Only checked: no test ran and nothing was built.', file=sys.stderr, flush=True)
    return failed
