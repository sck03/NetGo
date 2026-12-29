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

    def run_script(self, name, *args, success=True):
        result = subprocess.run(
            [POWERSHELL, '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File',
             str(ROOT / name), *map(str, args)], cwd=ROOT, capture_output=True,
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
