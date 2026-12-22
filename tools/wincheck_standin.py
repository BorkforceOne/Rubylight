#!/usr/bin/env python3
"""Stand-in for the C compiler, archiver, resource compiler and linker of `dev.py wincheck` and `maccheck`.

Clippy never links, so the files these tools would make are only looked for, never read: this
writes empty ones. Nothing built with it can run.
"""
import os, pathlib, shutil, sys


def arguments(argv):
    """argv with the @response files (long command lines) unfolded."""
    found = []
    for arg in argv:
        if arg.startswith('@') and pathlib.Path(arg[1:]).is_file():
            text = pathlib.Path(arg[1:]).read_text(encoding='utf-8')
            found += [line.strip().strip('"') for line in text.splitlines() if line.strip()]
        else:
            found.append(arg)
    return found


def output(args):
    """The file a compiler, windres or the linker is told to write (-o, --output), or an archiver (ar cq <file>)."""
    for index, arg in enumerate(args):
        if arg in ('-o', '--output') and index + 1 < len(args):
            return args[index + 1]
        if arg.startswith('--output='):
            return arg.split('=', 1)[1]
    if len(args) > 1 and args[0].strip('-').isalpha() and args[1].endswith(('.a', '.lib')):
        return args[1]
    return None


def main(argv, name=''):
    args = arguments(argv)
    if name == 'xcrun':
        # Build scripts ask it for a tool, the SDK's folder, its version or Clang's libraries.
        tools = pathlib.Path(__file__).resolve().parents[1]
        print(tools / 'standin' if '--find' in args else '26.0' if '--show-sdk-version' in args else
              tools if '--print-resource-dir' in args else '/')
        return 0
    if name == 'clang' and '-arch' not in args:
        # Not for a Mac: this system may link its own build scripts with Clang.
        others = [folder for folder in os.environ['PATH'].split(os.pathsep)
                  if pathlib.Path(folder) != pathlib.Path(__file__).parent]
        real = shutil.which('clang', path=os.pathsep.join(others))
        if not real:
            print('clang is not on PATH', file=sys.stderr)
            return 127
        os.execv(real, [real, *argv])
    if '-V' in args or '--version' in args:
        # embed-resource looks for the first name, cc and aws-lc-sys for the second.
        print('GNU windres (stand-in of dev.py wincheck), clang version 21.0.0')
        return 0
    target = output(args)
    if target:
        path = pathlib.Path(target)
        path.parent.mkdir(parents=True, exist_ok=True)
        path.touch()
    return 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:], pathlib.Path(sys.argv[0]).name))
