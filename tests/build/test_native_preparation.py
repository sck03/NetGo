"""Regression coverage for the SDK layout used by clean Windows builds."""
import io
import hashlib
from pathlib import Path
import runpy
import tempfile
import unittest
from unittest.mock import patch
import zipfile

ROOT = Path(__file__).resolve().parents[2]
PREPARATION = runpy.run_path(str(ROOT / 'scripts/prepare-rust.py'))
EXTRACT = PREPARATION['extract_windows_sdk']
PREPARE = PREPARATION['prepare_windows_sdk']


class WindowsSDKPreparation(unittest.TestCase):
    def archive(self, entries):
        data = io.BytesIO()
        with zipfile.ZipFile(data, 'w') as archive:
            for name, content in entries.items():
                archive.writestr(name, content)
        data.seek(0)
        return data

    def destination(self):
        parent = ROOT / '.cache/tests/native-preparation'
        parent.mkdir(parents=True, exist_ok=True)
        temporary = tempfile.TemporaryDirectory(dir=parent)
        self.addCleanup(temporary.cleanup)
        return Path(temporary.name) / 'sdk'

    def test_selects_dll_beside_compiler_when_redist_copy_exists(self):
        archive = self.archive({
            'c/bin/10.0.28000.0/x64/fxc.exe': b'compiler',
            'c/bin/10.0.28000.0/x64/d3dcompiler_47.dll': b'compiler-library',
            'c/Redist/D3D/x64/d3dcompiler_47.dll': b'redistribution-library',
        })
        destination = self.destination()
        EXTRACT(archive, destination)
        self.assertEqual((destination / 'fxc.exe').read_bytes(), b'compiler')
        self.assertEqual((destination / 'd3dcompiler_47.dll').read_bytes(), b'compiler-library')

    def test_rejects_missing_compiler_dll_before_writing(self):
        archive = self.archive({
            'c/bin/10.0.28000.0/x64/fxc.exe': b'compiler',
            'c/Redist/D3D/x64/d3dcompiler_47.dll': b'redistribution-library',
        })
        destination = self.destination()
        with self.assertRaises(ValueError):
            EXTRACT(archive, destination)
        self.assertFalse(destination.exists())

    def test_rejects_ambiguous_compiler_versions(self):
        archive = self.archive({
            'c/bin/10.0.28000.0/x64/fxc.exe': b'first',
            'c/bin/10.0.28001.0/x64/fxc.exe': b'second',
        })
        with self.assertRaises(ValueError):
            EXTRACT(archive, self.destination())

    def test_refreshes_outdated_or_incomplete_sdk_and_reuses_current_install(self):
        version = PREPARATION['WINDOWS_SDK_VERSION']
        for installed_version, with_library in (('old', True), (version, False), (version, True)):
            with self.subTest(installed_version=installed_version, with_library=with_library):
                root = self.destination()
                destination = root / '.tools/windows-sdk'
                destination.mkdir(parents=True)
                (destination / 'fxc.exe').write_bytes(b'old-compiler')
                (destination / 'version.txt').write_text(installed_version, encoding='ascii')
                if with_library:
                    (destination / 'd3dcompiler_47.dll').write_bytes(b'old-library')
                archive = root / 'source.nupkg'
                archive.write_bytes(self.archive({
                    'c/bin/10.0.28000.0/x64/fxc.exe': b'new-compiler',
                    'c/bin/10.0.28000.0/x64/d3dcompiler_47.dll': b'new-library',
                }).getvalue())
                digest = hashlib.sha512(archive.read_bytes()).hexdigest()
                with patch.dict(PREPARE.__globals__, ROOT=root, WINDOWS_SDK_SHA512=digest), \
                        patch.dict(PREPARE.__globals__, download=lambda *args: archive):
                    PREPARE()
                    # A complete, matching install must avoid another download.
                    with patch.dict(PREPARE.__globals__, download=lambda *_: self.fail('redundant SDK download')):
                        PREPARE()
                expected = b'old-compiler' if installed_version == version and with_library else b'new-compiler'
                self.assertEqual((destination / 'fxc.exe').read_bytes(), expected)
                self.assertEqual((destination / 'version.txt').read_text(encoding='ascii').strip(), version)

    def test_checksum_failure_keeps_previous_sdk(self):
        root = self.destination()
        destination = root / '.tools/windows-sdk'
        destination.mkdir(parents=True)
        (destination / 'fxc.exe').write_bytes(b'old-compiler')
        (destination / 'version.txt').write_text('old', encoding='ascii')
        archive = root / 'corrupt.nupkg'
        archive.write_bytes(b'corrupt')
        with patch.dict(PREPARE.__globals__, ROOT=root, download=lambda *_: archive):
            with self.assertRaisesRegex(ValueError, 'Windows SDK checksum mismatch'):
                PREPARE()
        self.assertEqual((destination / 'fxc.exe').read_bytes(), b'old-compiler')
        self.assertEqual((destination / 'version.txt').read_text(encoding='ascii'), 'old')


if __name__ == '__main__':
    unittest.main()
