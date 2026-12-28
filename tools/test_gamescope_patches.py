#!/usr/bin/env python3
"""The Gamescope patches still fit onto each other. packaging/gamescope/build.sh applies them without context,
so a line added by one moves the insertions of the later ones without an error: each must start from the file
exactly as the one before left it."""
import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent / 'packaging/gamescope'


def chain(patches):
    """Yields (patch, file, starts from, left by the one before) for each file more than one patch changes."""
    left = {}
    for name, text in patches:
        for file, before, after in re.findall(
                r'^diff --git a/\S+ b/(\S+)\n(?:[a-z].*\n)*?index ([0-9a-f]{40})\.\.([0-9a-f]{40})', text, re.M):
            if file in left:
                yield name, file, before, left[file]
            left[file] = after


class GamescopePatches(unittest.TestCase):
    def test_each_patch_starts_where_the_one_before_ended(self):
        order = sorted(ROOT.glob('patches/*.patch')) + sorted(ROOT.glob('patches/session/*.patch'))
        links = list(chain([(p.name, p.read_text(encoding='utf-8')) for p in order]))
        self.assertGreater(len(links), 5)
        for name, file, before, left in links:
            self.assertEqual(before, left, f'{name} was not made anew after an earlier patch changed {file}')

    def test_the_build_applies_them_in_this_order(self):
        build = (ROOT / 'build.sh').read_text(encoding='utf-8')
        self.assertIn('for patch in "$here"/patches/*.patch "$here"/patches/session/*.patch; do', build)


if __name__ == '__main__':
    unittest.main()
