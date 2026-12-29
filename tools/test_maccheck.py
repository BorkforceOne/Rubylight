import os, pathlib, re, subprocess, sys, tempfile, unittest
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import dev, maccheck, wincheck  # noqa: E402


class Commands(unittest.TestCase):
    def test_without_arguments_it_runs_the_clippy_commands_of_the_mac_job(self):
        workflow = (dev.ROOT / '.github/workflows/nightjar-macos.yml').read_text(encoding='utf-8')
        expected = [' '.join(sorted(line.split())) for line in re.findall(r'cargo (clippy .*)', workflow)]
        ours, aborts = [], []
        for command, abort in maccheck.commands([]):
            # The Mac job's one package without std leaves --keep-going out; its target is its own system.
            words = ' '.join(command).replace(f' --target {maccheck.TARGET}', '')
            ours.append(' '.join(sorted((words.replace(' --keep-going', '') if abort else words).split())))
            aborts.append(abort)
        self.assertEqual(ours, expected)
        self.assertEqual(aborts, [False, True])

    def test_arguments_choose_packages(self):
        ((one, abort),) = maccheck.commands(['-p', 'nightjar-core'])
        self.assertNotIn('--workspace', one)
        self.assertFalse(abort)
        self.assertTrue(maccheck.commands(['-p', maccheck.ABORTS])[0][1])
        ((app, _),) = maccheck.commands([], maccheck.IOS)
        self.assertEqual(app[:3], ['clippy', '-p', 'nightjar-desktop'])
        self.assertIn(maccheck.IOS, app)
        self.assertNotIn('--all-targets', app)
        self.assertNotIn('-D', app)
        for args in (['--release'], ['--target=aarch64-apple-ios'], ['--target-dir', 'target']):
            with self.assertRaises(ValueError, msg=args):
                maccheck.commands(args)


@unittest.skipUnless(sys.platform.startswith('linux'), 'the command is for Linux')
class Run(unittest.TestCase):
    def test_its_builds_stay_in_a_folder_of_their_own_and_a_first_error_stays_one(self):
        runs = []

        def cargo(argv, root, tools):
            runs.append((argv, os.environ['CARGO_PROFILE_DEV_PANIC']))
            self.assertEqual({path.name for path in pathlib.Path(tools).iterdir()}, {'clang', 'xcrun'})
            return 101 if len(runs) == 1 else 0
        with tempfile.TemporaryDirectory() as pool, mock.patch.dict(os.environ, {'RUBYLIGHT_TARGET_POOL': pool}), \
                mock.patch.object(wincheck, 'add_target') as added, mock.patch.object(maccheck.dev_cargo, 'main', side_effect=cargo):
            target = str(maccheck.build_lock.pool_directory() / 'maccheck')
            self.assertEqual(maccheck.main([]), 101)
        self.assertEqual(added.call_args.args[1], maccheck.TARGET)
        self.assertEqual([argv[:3] for argv, _ in runs], [['--client', '--target-dir', target]] * 2)
        self.assertEqual([panic for _, panic in runs], ['unwind', 'abort'])

    def test_build_scripts_find_the_stand_ins_by_name(self):
        with tempfile.TemporaryDirectory() as tools:
            env = maccheck.environment(dev.ROOT, tools)
            self.assertEqual(env['CARGO_INCREMENTAL'], '0')
            times = {path: path.stat().st_mtime_ns for path in pathlib.Path(tools).rglob('*') if path.is_file()}
            self.assertEqual({path.name for path in times}, {'standin', 'swiftc', 'clang', 'xcrun', 'libde265.a', 'libclang_rt.ios.a', 'sdl3.pc'})
            for name in ('standin', 'swiftc', 'bin/clang', 'bin/xcrun'):
                self.assertTrue(os.access(pathlib.Path(tools, name), os.X_OK), name)
            # A second run leaves them alone, or Cargo would run the build scripts again.
            self.assertEqual(maccheck.environment(dev.ROOT, tools), env)
            self.assertEqual(times, {path: path.stat().st_mtime_ns for path in times})


@unittest.skipUnless(sys.platform.startswith('linux'), 'starts the stand-ins themselves')
class Tools(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.tools = pathlib.Path(folder.name, 'tools')
        maccheck.environment(dev.ROOT, self.tools, maccheck.IOS)
        self.real = pathlib.Path(folder.name, 'real')
        self.real.mkdir()
        (self.real / 'clang').write_text('#!/bin/sh\necho real "$@"\n', encoding='utf-8')
        (self.real / 'clang').chmod(0o755)

    def ask(self, *command):
        path = os.pathsep.join([str(self.tools / 'bin'), str(self.real), os.environ['PATH']])
        return subprocess.run(command, capture_output=True, text=True, check=True, env={**os.environ, 'PATH': path}).stdout.strip()

    def test_xcrun_answers_with_paths_that_exist(self):
        self.assertEqual(self.ask('xcrun', '--sdk', 'iphoneos', '--find', 'ar'), str(self.tools / 'standin'))
        self.assertTrue(pathlib.Path(self.ask('xcrun', '--sdk', 'iphoneos', '--show-sdk-path')).is_dir())
        clang = self.ask('xcrun', '--sdk', 'iphoneos', 'clang', '--print-resource-dir')
        self.assertTrue(pathlib.Path(clang, 'lib/darwin/libclang_rt.ios.a').is_file(), clang)

    def test_ios_bridge_finds_swift_by_the_compiler(self):
        compiler = pathlib.Path(self.ask('xcrun', '--sdk', 'iphoneos', '--find', 'clang'))
        made = self.tools / 'stream_activity.o'
        self.ask(str(compiler.with_name('swiftc')), '-emit-object', 'Activity.swift', '-o', str(made))
        self.assertEqual(made.read_bytes(), b'')

    def test_clang_is_replaced_for_macs_only(self):
        made = self.tools / 'made.o'
        self.assertEqual(self.ask('clang', '-fobjc-arc', '-arch', 'arm64', '-c', 'x.m', '-o', str(made)), '')
        self.assertEqual(made.read_bytes(), b'')
        # Build scripts of this system are linked with it where Cargo is set up so.
        self.assertEqual(self.ask('clang', '-o', 'build-script', 'main.o'), 'real -o build-script main.o')


if __name__ == '__main__':
    unittest.main()
