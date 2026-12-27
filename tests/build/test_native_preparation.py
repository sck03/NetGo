"""Regression coverage for the SDK layout used by clean Windows builds."""
import io
from pathlib import Path
import runpy
import tempfile
import unittest
import zipfile

ROOT = Path(__file__).resolve().parents[2]
EXTRACT = runpy.run_path(str(ROOT / 'scripts/prepare-rust.py'))['extract_windows_sdk']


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


if __name__ == '__main__':
    unittest.main()
