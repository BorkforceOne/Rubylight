#!/usr/bin/env python3
"""Linux package metadata and postinstall scriptlet invariants."""
import os
import pathlib
import re
import shutil
import subprocess
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent / 'packaging/linux'


def _posix_shell(name: str) -> str | None:
    if os.name != 'posix':
        return None
    return shutil.which(name)


class LinuxPackaging(unittest.TestCase):
    def test_postinstall_sets_sbin_path_before_admin_tools(self):
        script = ROOT / 'postinstall.sh'
        text = script.read_text(encoding='utf-8')
        if sh := _posix_shell('sh'):
            syntax = subprocess.run([sh, '-n', str(script)], capture_output=True, text=True)
            self.assertEqual(syntax.returncode, 0, syntax.stderr)

        path_match = re.search(
            r'^PATH="\$\{PATH:\+\$PATH:\}/usr/sbin:/sbin"$', text, re.MULTILINE
        )
        self.assertIsNotNone(
            path_match,
            'postinstall.sh must append /usr/sbin:/sbin to PATH for distros like openSUSE',
        )
        for tool in ('modprobe', 'udevadm', 'setcap'):
            tool_match = re.search(rf'\b{tool}\b', text)
            self.assertIsNotNone(tool_match, f'postinstall.sh missing {tool}')
            self.assertLess(
                path_match.start(),
                tool_match.start(),
                f'PATH must include /usr/sbin:/sbin before calling {tool}',
            )

    def test_rpm_recommends_setcap_and_libpsx_across_fedora_and_opensuse(self):
        script = ROOT / 'package.sh'
        text = script.read_text(encoding='utf-8')
        if bash := _posix_shell('bash'):
            syntax = subprocess.run([bash, '-n', str(script)], capture_output=True, text=True)
            self.assertEqual(syntax.returncode, 0, syntax.stderr)

        rpm_block = re.search(
            r'^\s+rpm:\n(?P<body>(?:^\s{4,}.*\n)+)', text, re.MULTILINE
        )
        self.assertIsNotNone(rpm_block, 'package.sh missing overrides.rpm block')
        recommends = re.search(
            r'^\s+recommends:\s*\[(?P<items>[^\]]+)\]',
            rpm_block.group('body'),
            re.MULTILINE,
        )
        self.assertIsNotNone(recommends, 'package.sh missing overrides.rpm.recommends')
        items = [item.strip().strip('"\'') for item in recommends.group('items').split(',')]

        self.assertIn(
            '/usr/sbin/setcap',
            items,
            'RPM recommends must request /usr/sbin/setcap so openSUSE pulls libcap-progs and Fedora/RHEL pulls libcap',
        )
        self.assertIn(
            'libpsx.so.2()(64bit)',
            items,
            'RPM recommends must request libpsx.so.2()(64bit) so openSUSE pulls libpsx2 and Fedora/RHEL pulls libcap',
        )
        self.assertNotIn(
            'libcap',
            items,
            'bare libcap does not provide setcap on openSUSE (use /usr/sbin/setcap + libpsx.so.2()(64bit))',
        )


if __name__ == '__main__':
    unittest.main()
