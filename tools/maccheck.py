"""`dev.py maccheck`: whether Nightjar's Rust code for macOS compiles and Clippy is quiet, on Linux.

usage: python3 tools/dev.py maccheck [--ios] [cargo clippy arguments] [-- lint flags]

Without arguments it runs both Clippy commands of nightjar-macos.yml for Apple silicon, tests included.
With arguments, only what they name, such as `-p nightjar-core`. --ios checks the app
for iPhones instead, where warnings are allowed as in its own jobs.

It checks and builds nothing: no test runs, and Objective-C, Metal and C code is left out. As in wincheck.py
empty stand-ins replace Apple's clang, swiftc, ar and xcrun and nothing is linked. bindgen reads this system's FFmpeg
headers, whose types are the same on every 64-bit Unix. Needs what Nightjar's desktop needs on Linux.
"""
import os, pathlib, subprocess, sys

import build_lock, dev_cargo, dev, wincheck


TARGET = 'aarch64-apple-darwin'
IOS = 'aarch64-apple-ios'
# No std, so it can't unwind: it needs a command of its own.
ABORTS = 'rubylight-protocol-ffi'


def commands(argv, target=TARGET):
    """The Cargo commands for this command's arguments, each with whether it aborts on a panic."""
    split = argv.index('--') if '--' in argv else len(argv)
    chosen, lints = list(argv[:split]), list(argv[split + 1:])
    if not lints and target != IOS:  # the iOS jobs run no Clippy: there only errors count
        lints = ['-D', 'warnings']
    if wincheck.names(chosen, wincheck.REFUSED):
        raise ValueError(f'maccheck only checks the debug profile for {target}: leave out {", ".join(wincheck.REFUSED)}')

    def clippy(args):
        # No test is ever built for an iPhone.
        extra = [] if target == IOS or wincheck.names(args, wincheck.TARGETS) else ['--all-targets']
        return ['clippy', *args, *extra, '--keep-going', '--locked', '--target', target, '--', *lints]

    if wincheck.names(chosen, wincheck.PACKAGES):
        return [(clippy(chosen), ABORTS in ' '.join(chosen))]
    if target == IOS:
        return [(clippy(['-p', 'nightjar-desktop', *chosen]), False)]
    return [(clippy(['--workspace', '--exclude', ABORTS, '--features', 'nightjar-desktop/demo-library', *chosen]), False),
            (clippy(['-p', ABORTS, *chosen]), True)]


def environment(root, tools, target=TARGET):
    """What the build scripts see. Fills the folder `tools`, always the same one: they run again when a path changes."""
    tools, key = pathlib.Path(tools), target.replace('-', '_')
    program = (pathlib.Path(root) / wincheck.STANDIN).read_bytes()
    for name, content in {
        # The iOS bridge locates swiftc beside the compiler returned by xcrun --find clang.
        **{name: program for name in ('standin', 'swiftc', 'bin/clang', 'bin/xcrun')},
        # Only for linking: SDL's bindings come with its crate, libde265's are written by hand.
        'lib/libde265.a': b'',
        'lib/darwin/libclang_rt.ios.a': b'',
        'lib/pkgconfig/sdl3.pc': b'Name: sdl3\nDescription: stand-in\nVersion: 3.4.20\nLibs: -lSDL3\n',
    }.items():
        path = tools / name
        if not path.is_file() or path.read_bytes() != content:
            path.parent.mkdir(parents=True, exist_ok=True)
            new = path.with_name(f'{path.name}.{os.getpid()}')
            new.write_bytes(content)
            new.chmod(0o755)
            new.replace(path)
    standin = tools / 'standin'
    return {
        **{f'{tool}_{key}': str(standin) for tool in ('CC', 'CXX', 'AR')},
        f'CARGO_TARGET_{key.upper()}_LINKER': str(standin),
        'PKG_CONFIG_ALLOW_CROSS': '1',
        'PKG_CONFIG_PATH': os.pathsep.join(filter(None, [str(tools / 'lib/pkgconfig'), os.environ.get('PKG_CONFIG_PATH')])),
        'NIGHTJAR_LIBDE265_DIR': str(tools),
        **({'NIGHTJAR_IOS_DEPS_DIR': str(tools)} if target == IOS else {}),
        f'BINDGEN_EXTRA_CLANG_ARGS_{key}': '--target=x86_64-unknown-linux-gnu',
        'RUBYLIGHT_NO_SCCACHE': '1',
        'CARGO_INCREMENTAL': '0',
    }


def main(argv, root=None):
    root = pathlib.Path(root or dev.ROOT).resolve()
    if argv[:1] in (['-h'], ['--help']):
        print(__doc__)
        return 0
    if not sys.platform.startswith('linux'):
        print('maccheck is for Linux; on a Mac run Clippy itself (client/docs/building.md)', file=sys.stderr)
        return 2
    # Folders of its own: what was built with stand-ins never meets a real build.
    target = build_lock.pool_directory() / 'maccheck'
    tools = target.with_name('maccheck-tools')
    try:
        chosen = IOS if '--ios' in argv else TARGET
        todo = commands([arg for arg in argv if arg != '--ios'], chosen)
        wincheck.add_target(root, chosen)
        os.environ.update(environment(root, tools, chosen))
    except (OSError, ValueError, RuntimeError, subprocess.CalledProcessError) as error:
        print(f'maccheck: {error}', file=sys.stderr)
        return 2
    wincheck.drop_wrappers()
    failed = 0
    for command, aborts in todo:
        os.environ['CARGO_PROFILE_DEV_PANIC'] = 'abort' if aborts else 'unwind'
        failed = dev_cargo.main(['--client', '--target-dir', str(target), '--label', f'maccheck {root}', '--',
                                 *command], root, tools / 'bin') or failed
    print(f'maccheck: Nightjar for {"iOS" if chosen == IOS else "macOS"} {"has errors" if failed else "compiles"}. '
          'Only checked: no test ran and nothing was built.', file=sys.stderr, flush=True)
    return failed
