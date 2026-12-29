import hashlib, io, os, pathlib, re, subprocess, sys, tarfile, tempfile, unittest
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import dev, wincheck, wincheck_standin  # noqa: E402


class Commands(unittest.TestCase):
    def test_without_arguments_it_checks_what_the_windows_lint_stage_checks(self):
        host, service = wincheck.commands([])
        self.assertEqual(host[:3], ['clippy', '--workspace', '--all-targets'])
        self.assertEqual(service[:4], ['clippy', '--manifest-path', 'rust/service/Cargo.toml', '--all-targets'])
        for command in (host, service):
            for part in ('--keep-going', '--locked', f'--target {wincheck.TARGET}', '-- -D warnings'):
                self.assertIn(part, ' '.join(command))
        build = (dev.ROOT / 'rust/build.ps1').read_text(encoding='utf-8')
        self.assertEqual(re.findall(r'cargo \$toolchain (clippy .*)', build)[-2:], [
            'clippy --workspace --all-targets --keep-going --locked -- -D warnings',
            'clippy --manifest-path $serviceManifest --all-targets --locked -- -D warnings'])

    def test_arguments_choose_packages_targets_and_lints(self):
        (one,) = wincheck.commands(['-p', 'butterpollo-host', '--lib', '--', '-W', 'clippy::all'])
        self.assertNotIn('--workspace', one)
        self.assertNotIn('--all-targets', one)
        self.assertEqual(one[-3:], ['--', '-W', 'clippy::all'])
        self.assertEqual(len(wincheck.commands(['-pbutterpollo-host'])), 1)
        self.assertEqual(len(wincheck.commands(['--message-format', 'short'])), 2)

    def test_it_refuses_release_builds_and_other_targets(self):
        for args in (['--release'], ['-r'], ['--profile', 'release'], ['--profile=release'],
                     ['--target=x86_64-pc-windows-msvc'], ['--target-dir', 'target']):
            with self.assertRaises(ValueError, msg=args):
                wincheck.commands(args)

    @unittest.skipIf(os.name == 'nt', 'the command is not for Windows')
    def test_its_builds_stay_in_a_folder_of_their_own(self):
        runs = []
        with tempfile.TemporaryDirectory() as pool, \
                mock.patch.dict(os.environ, {'RUBYLIGHT_TARGET_POOL': pool, 'RUSTC_WRAPPER': 'sccache'}), \
                mock.patch.object(wincheck, 'add_target'), \
                mock.patch.object(wincheck, 'vulkan_include', return_value='vulkan'), \
                mock.patch.object(wincheck.dev_cargo, 'main', side_effect=lambda argv, root: runs.append(argv) or len(runs) % 2):
            pool_wincheck = str(wincheck.build_lock.pool_directory() / 'wincheck')
            self.assertEqual(wincheck.main([]), 1)
            self.assertNotIn('RUSTC_WRAPPER', os.environ)
        self.assertEqual([argv[:2] for argv in runs], [['--target-dir', pool_wincheck]] * 2)


class NeverPackaged(unittest.TestCase):
    def test_the_stand_ins_need_the_variable_that_packaging_refuses(self):
        name = 'BUTTERPOLLO_SHADER_PLACEHOLDERS'
        self.assertEqual(wincheck.environment(dev.ROOT, 'vulkan')[name], '1')
        self.assertEqual(wincheck.environment(dev.ROOT, 'vulkan')['CARGO_INCREMENTAL'], '0')
        build = (dev.ROOT / 'rust/build.ps1').read_text(encoding='utf-8')
        self.assertIn(f'if ($Package -and $env:{name}) {{', build)
        script = (dev.ROOT / 'rust/windows/abi/build.rs').read_text(encoding='utf-8')
        shaders = (dev.ROOT / 'rust/windows/abi/build_shaders.rs').read_text(encoding='utf-8')
        # The check runs before any binding is written, and Windows never reads the stand-in headers.
        self.assertLess(script.index('shaders::compile(&out)'), script.index('generate_abi(&out)'))
        self.assertIn('if cfg!(windows) {\n        return builder;', script)
        self.assertRegex(shaders, r'if foreign_check\(')

    def test_the_files_it_points_to_exist(self):
        env = wincheck.environment(dev.ROOT, 'vulkan')
        self.assertTrue(pathlib.Path(env['BUTTERPOLLO_PYROWAVE_ROOT'], 'include/pyrowave/pyrowave.h').is_file())
        mode = subprocess.run(['git', 'ls-files', '-s', wincheck.STANDIN], cwd=dev.ROOT, capture_output=True, text=True).stdout
        if mode:
            self.assertTrue(mode.startswith('100755'), 'Cargo starts the stand-in itself')


class VulkanHeaders(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root, self.cache = pathlib.Path(folder.name, 'repo'), pathlib.Path(folder.name, 'cache')
        packed = io.BytesIO()
        with tarfile.open(fileobj=packed, mode='w:gz') as archive:
            info = tarfile.TarInfo('Vulkan-Headers-1/include/vulkan/vulkan.h')
            info.size = 3
            archive.addfile(info, io.BytesIO(b'// '))
        self.data = packed.getvalue()
        self.pin(hashlib.sha256(self.data).hexdigest())

    def pin(self, sha256):
        path = self.root / wincheck.VULKAN_PIN
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(f'vulkan_version=1.2.3\nvulkan_sha256={sha256}\n', encoding='utf-8')

    def test_they_are_downloaded_once(self):
        fetched = []
        for _ in range(2):
            include = wincheck.vulkan_include(self.root, self.cache, lambda url: fetched.append(url) or self.data)
            self.assertTrue((include / 'vulkan/vulkan.h').is_file())
        self.assertEqual(fetched, [wincheck.VULKAN_URL.format('1.2.3')])
        self.assertEqual(len(list(self.cache.iterdir())), 1)

    def test_other_bytes_are_refused(self):
        self.pin('0' * 64)
        with self.assertRaisesRegex(RuntimeError, 'SHA-256'):
            wincheck.vulkan_include(self.root, self.cache, lambda url: self.data)
        self.assertFalse(self.cache.exists())

    def test_the_repository_has_a_pin(self):
        version, sha256 = wincheck.vulkan_pin(dev.ROOT)
        self.assertRegex(version, r'^\d+\.\d+\.\d+$')
        self.assertRegex(sha256, r'^[0-9a-f]{64}$')


class StandIn(unittest.TestCase):
    def test_it_writes_an_empty_file_where_each_tool_would_write(self):
        with tempfile.TemporaryDirectory() as folder:
            at = pathlib.Path(folder)
            (at / 'long.rsp').write_text(f'"-o"\n"{at / "linked.exe"}"\n', encoding='utf-8')
            for name, args in {
                'new/code.o': ['-c', 'code.c', '-o', str(at / 'new/code.o')],
                'libcode.a': ['cq', str(at / 'libcode.a'), 'code.o'],
                'icon.lib': ['--input', 'icon.rc', '--output-format=coff', '--output', str(at / 'icon.lib')],
                'linked.exe': [f'@{at / "long.rsp"}'],
            }.items():
                self.assertEqual(wincheck_standin.main(args), 0)
                self.assertEqual((at / name).read_bytes(), b'', name)

    def test_it_never_empties_a_file(self):
        with tempfile.TemporaryDirectory() as folder:
            kept = pathlib.Path(folder, 'kept.o')
            kept.write_bytes(b'kept')
            wincheck_standin.main(['-o', str(kept)])
            self.assertEqual(kept.read_bytes(), b'kept')


if __name__ == '__main__':
    unittest.main()
