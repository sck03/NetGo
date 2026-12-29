"""Check launchers and generated Xcode metadata without requiring a platform SDK."""
import json
from pathlib import Path
import runpy
import struct
import sys
import tempfile
from types import SimpleNamespace
import unittest
import zipfile

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'scripts'))
from apple_project import check_ios_dependencies, create
from build_config import model_contract

build = runpy.run_path(str(ROOT / 'scripts/build-rust.py'))
linux_launcher = build['linux_launcher']


class ClientAssets(unittest.TestCase):
    def setUp(self):
        parent = ROOT / '.cache/tests/client-assets'
        parent.mkdir(parents=True, exist_ok=True)
        temporary = tempfile.TemporaryDirectory(dir=parent)
        self.addCleanup(temporary.cleanup)
        self.output = Path(temporary.name)

    def test_manifest_matches_rust_and_selected_release(self):
        args = SimpleNamespace(target='windows', arch='amd64', version='0.5.0-rc.2')
        build['manifest'](self.output, args)
        info = (self.output / 'BUILDINFO.json').read_bytes()
        metadata = json.loads(info)
        self.assertEqual(metadata['version'], args.version)
        self.assertEqual(set(model_contract()), {'protocol', 'schema', 'remote_wire_version'})
        for field, value in model_contract().items():
            self.assertEqual(metadata[field], value)
        import hashlib
        self.assertEqual((self.output/'SHA256SUMS').read_text(), f'{hashlib.sha256(info).hexdigest()}  BUILDINFO.json\n')

    def test_linux_launcher(self):
        for remote, app_id, binary in [(True, 'org.netgo.remote', 'netgo-remote'),
                                       (False, 'org.netgo.client', 'netgo-desktop')]:
            linux_launcher(self.output, remote)
            share = self.output / 'share'
            launcher = (share / 'applications' / f'{app_id}.desktop').read_text()
            self.assertIn(f'Exec={binary}\nIcon={app_id}\n', launcher)
            self.assertIn('Terminal=false', launcher)
            self.assertEqual((share / 'icons/hicolor/scalable/apps' / f'{app_id}.svg').read_bytes(),
                             (ROOT / 'assets/netgo.svg').read_bytes())

    def test_package_rebuild_excludes_retired_files_and_keeps_last_good_zip(self):
        args = SimpleNamespace(target='linux-client', arch='amd64', version='0.5.0')
        output = self.output / 'client.zip'
        with build['package'](args, output) as folder:
            (folder / 'retired.so').write_bytes(b'old')
        with build['package'](args, output) as folder:
            (folder / 'netgo-desktop').write_bytes(b'new')
        with zipfile.ZipFile(output) as archive:
            self.assertEqual(set(archive.namelist()), {
                'netgo-desktop', 'BUILDINFO.json', 'SHA256SUMS', 'THIRD_PARTY_NOTICES.md',
            })
            self.assertNotIn(b'retired', archive.read('SHA256SUMS'))
        previous = output.read_bytes()
        with self.assertRaises(FileNotFoundError), build['package'](args, output):
            raise FileNotFoundError('incomplete build')
        self.assertEqual(output.read_bytes(), previous)

    def test_apple_icons(self):
        project = create(self.output, self.output/'sdk.a')
        pbx = (project / 'project.pbxproj').read_text(encoding='utf-8')
        self.assertIn('folder.assetcatalog', pbx)
        self.assertIn('"ASSETCATALOG_COMPILER_APPICON_NAME" = "AppIcon"', pbx)
        self.assertIn('NetGoTunnel.appex', pbx)
        catalog = ROOT / 'apps/apple/iOS/Assets.xcassets/AppIcon.appiconset'
        image = json.loads((catalog/'Contents.json').read_text())['images'][0]
        png = (catalog/image['filename']).read_bytes()
        self.assertEqual(struct.unpack('>IIBB', png[16:26]), (1024, 1024, 8, 2))
        icns = (ROOT/'assets/netgo.icns').read_bytes()
        self.assertEqual(struct.unpack('>4sI', icns[:8]), (b'icns', len(icns)))

    def test_ios_sdk_is_linked_statically_in_both_targets(self):
        sdk = self.output / 'libnetgo_sdk.a'
        project = create(self.output, sdk)
        pbx = (project / 'project.pbxproj').read_text(encoding='utf-8')
        self.assertEqual(pbx.count(json.dumps(str(sdk.resolve()))), 4)  # app and tunnel, debug and release
        self.assertNotIn('LIBRARY_SEARCH_PATHS', pbx)
        with self.assertRaises(ValueError):
            create(self.output, sdk.with_suffix('.dylib'))
        system = 'NetGo:\n\t/usr/lib/libSystem.B.dylib (compatibility version 1.0.0)\n'
        check_ios_dependencies(system)
        for path in ('/Users/runner/build/libnetgo_sdk.dylib', '@rpath/libnetgo_sdk.dylib'):
            with self.assertRaisesRegex(ValueError, 'libnetgo_sdk'):
                check_ios_dependencies(system + '\t' + path + ' (compatibility version 0.0.0)\n')
