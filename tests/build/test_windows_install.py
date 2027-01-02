"""Exercise install ownership and data preservation with disposable packages."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
POWERSHELL = shutil.which('pwsh') or shutil.which('powershell')


@unittest.skipUnless(os.name == 'nt' and POWERSHELL, 'Windows PowerShell installation')
class WindowsInstall(unittest.TestCase):
    def setUp(self):
        parent = ROOT / '.cache/tests/windows-install'
        parent.mkdir(parents=True, exist_ok=True)
        temporary = tempfile.TemporaryDirectory(dir=parent)
        self.addCleanup(temporary.cleanup)
        self.folder = Path(temporary.name)

    def package(self, remote):
        source = self.folder / ('remote-package' if remote else 'full-package')
        source.mkdir()
        names = ['NetGoRemote.exe' if remote else 'NetGo.exe',
                 'THIRD_PARTY_NOTICES.md', 'LIBAOM-LICENSE.txt', 'LIBAOM-PATENTS.txt']
        if not remote:
            names += ['netgo-agent.exe', 'wintun.dll', 'WINTUN-LICENSE.txt', 'WINTUN-README.md']
        for name in names:
            (source / name).write_bytes(b'fixture')
        shutil.copy2(ROOT / 'uninstall-client.ps1', source / 'uninstall-client.ps1')
        return source

    def service_package(self):
        package = self.package(False)
        shutil.copy2(ROOT / 'install-client.ps1', package)
        # Override platform adapters in the test copy only. The real installer
        # has no switch or environment variable to redirect system paths.
        helper = (ROOT / 'network-service.ps1').read_text('utf-8')
        mocks = (ROOT / 'tests/build/mock_windows_service.ps1').read_text('utf-8')
        (package / 'network-service.ps1').write_text(helper + '\n' + mocks, encoding='utf-8')
        return package

    def run_script(self, name, *args, success=True, fail_start=False, fail_dir=''):
        result = subprocess.run(
            [POWERSHELL, '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File',
             str(ROOT / name), *map(str, args)], cwd=ROOT, capture_output=True,
            env={**os.environ, 'NETGO_MOCK_SERVICE': str(self.folder),
                 'NETGO_MOCK_FAIL': '1' if fail_start else '', 'NETGO_MOCK_DIR_FAIL': fail_dir},
            text=True, encoding='utf-8', errors='replace')
        if success:
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        else:
            self.assertNotEqual(result.returncode, 0)
        return result

    def test_both_packages_uninstall_only_owned_files(self):
        for remote in (False, True):
            with self.subTest(remote=remote):
                destination = self.folder / ('remote-install' if remote else 'full-install')
                self.run_script('install-client.ps1', '-Source', self.package(remote),
                                '-Destination', destination, '-NoShortcuts')
                manifest = json.loads((destination / 'install-manifest.json').read_text('utf-8-sig'))
                self.assertEqual(manifest['app'], 'NetGoRemote' if remote else 'NetGo')
                database = destination / 'user.sqlite'
                database.write_bytes(b'user data')
                self.run_script('uninstall-client.ps1', '-Destination', destination)
                self.assertEqual(database.read_bytes(), b'user data')
                self.assertEqual({p.name for p in destination.iterdir()}, {'user.sqlite'})

    def test_service_rejects_remote_and_custom_locations_before_side_effects(self):
        destination = self.folder / 'custom'
        result = self.run_script('install-client.ps1', '-Source', self.package(True),
                                 '-NetworkService', '-NoShortcuts', success=False)
        self.assertIn('remote-only', result.stderr)
        result = self.run_script('install-client.ps1', '-Source', self.package(False),
                                 '-NetworkService', '-NoShortcuts', '-Destination', destination,
                                 success=False)
        self.assertIn('fixed Program Files', result.stderr)
        self.assertFalse(destination.exists())

    def test_service_lifecycle_preserves_state_and_checks_service_ownership(self):
        package = self.service_package()
        install = package / 'install-client.ps1'
        destination = self.folder / 'Program Files/NetGo'
        uninstall = destination / 'uninstall-client.ps1'
        registered = self.folder / 'registered.txt'
        self.run_script(install, '-NetworkService', '-NoShortcuts')
        expected = f'"{destination / "netgo-agent.exe"}" --windows-service'
        self.assertEqual(registered.read_text(), expected)
        state = self.folder / 'ProgramData/NetGoNetwork/State'
        profile = state / 'profile.json'
        profile.write_bytes(b'private')
        self.run_script(install, '-NetworkService', '-NoShortcuts', success=False)
        registered.write_text('other application', encoding='utf-8')
        self.run_script(uninstall, success=False)
        self.assertTrue(uninstall.is_file())
        self.assertFalse((self.folder / 'stopped.txt').exists())
        registered.write_text(expected, encoding='utf-8')
        self.run_script(uninstall)
        self.assertFalse(registered.exists())
        self.assertFalse(destination.exists())
        self.run_script(install, '-NetworkService', '-NoShortcuts')
        self.run_script(uninstall)
        self.assertEqual(profile.read_bytes(), b'private')
        (state / 'owner.sid').write_text('other account')
        self.run_script(install, '-NetworkService', '-NoShortcuts', success=False)
        self.assertFalse(destination.exists())
        self.assertFalse(registered.exists())

    def test_service_start_failure_rolls_back_program_and_registration(self):
        package = self.service_package()
        result = self.run_script(package / 'install-client.ps1', '-NetworkService', '-NoShortcuts',
                                 success=False, fail_start=True)
        self.assertIn('Simulated startup failure', result.stderr)
        self.assertTrue((self.folder / 'stopped.txt').is_file())
        self.assertFalse((self.folder / 'registered.txt').exists())
        self.assertFalse((self.folder / 'Program Files/NetGo').exists())

    def test_partial_service_setup_is_retryable(self):
        package = self.service_package()
        data = self.folder / 'ProgramData/NetGoNetwork'
        for directory in ('State', 'Control'):
            result = self.run_script(package / 'install-client.ps1', '-NetworkService',
                                     '-NoShortcuts', fail_dir=directory, success=False)
            self.assertIn('Simulated directory failure', result.stderr)
            self.assertFalse(data.exists())
            self.assertFalse((self.folder / 'registered.txt').exists())
        self.run_script(package / 'install-client.ps1', '-NetworkService', '-NoShortcuts')
        self.assertTrue((data / 'State/owner.sid').is_file())
        self.run_script(self.folder / 'Program Files/NetGo/uninstall-client.ps1')

    def test_only_matching_owned_installs_can_be_replaced(self):
        package = self.package(True)
        destination = self.folder / 'user'
        destination.mkdir()
        conflict = destination / 'THIRD_PARTY_NOTICES.md'
        conflict.write_bytes(b'unowned')
        args = ['-Source', package, '-Destination', destination, '-NoShortcuts']
        self.run_script('install-client.ps1', *args, success=False)
        self.assertEqual(conflict.read_bytes(), b'unowned')
        self.assertFalse((destination / 'NetGoRemote.exe').exists())
        conflict.unlink()
        self.run_script('install-client.ps1', *args)
        (package / 'NetGoRemote.exe').write_bytes(b'updated')
        self.run_script('install-client.ps1', *args)
        self.assertEqual((destination / 'NetGoRemote.exe').read_bytes(), b'updated')
        self.run_script('install-client.ps1', '-Source', self.package(False),
                        '-Destination', destination, '-NoShortcuts', success=False)
        self.assertFalse((destination / 'NetGo.exe').exists())

    def test_rejects_manifest_traversal_before_deleting_files(self):
        destination = self.folder / 'install'
        self.run_script('install-client.ps1', '-Source', self.package(True),
                        '-Destination', destination, '-NoShortcuts')
        protected = self.folder / 'user.sqlite'
        protected.write_bytes(b'user data')
        manifest = destination / 'install-manifest.json'
        data = json.loads(manifest.read_text('utf-8-sig'))
        data['files'].append('../user.sqlite')
        manifest.write_text(json.dumps(data), encoding='utf-8')
        self.run_script('uninstall-client.ps1', '-Destination', destination, success=False)
        self.assertEqual(protected.read_bytes(), b'user data')
        self.assertTrue((destination / 'NetGoRemote.exe').is_file())


if __name__ == '__main__':
    unittest.main()
