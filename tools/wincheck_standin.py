#!/usr/bin/env python3
"""Stand-in for the C compiler, archiver, resource compiler and linker of `dev.py wincheck`.

Clippy never links, so the files these tools would make are only looked for, never read: this
writes empty ones. Nothing built with it can run.
"""
import pathlib, sys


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


def main(argv):
    args = arguments(argv)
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
    sys.exit(main(sys.argv[1:]))
