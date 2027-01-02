"""Check launchers and generated Xcode metadata without requiring a platform SDK."""
from contextlib import nullcontext
import json
import os
from pathlib import Path
import runpy
import struct
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch
import zipfile

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'scripts'))
from apple_project import check_ios_dependencies, create
from build_config import config, marketing_version, model_contract

build = runpy.run_path(str(ROOT / 'scripts/build-rust.py'))
linux_launcher = build['linux_launcher']
prepare = runpy.run_path(str(ROOT / 'scripts/prepare-rust.py'))


class ClientAssets(unittest.TestCase):
    def setUp(self):
        parent = ROOT / '.cache/tests/client-assets'
        parent.mkdir(parents=True, exist_ok=True)
        temporary = tempfile.TemporaryDirectory(dir=parent)
        self.addCleanup(temporary.cleanup)
        self.output = Path(temporary.name)

    def test_apk_verifies_the_flavor_native_boundary(self):
        full = build['android_exports']('full')
        remote = build['android_exports']('remote')
        self.assertTrue(remote < full)
        self.assertTrue(any(name.endswith('_startNative') for name in remote))
        self.assertTrue(all(name.startswith('Java_org_netgo_runtime_Client_') for name in full - remote))
        apk = self.output/'test.apk'
        with zipfile.ZipFile(apk, 'w') as archive:
            archive.writestr('lib/arm64-v8a/libnetgo_sdk.so', b'fixture')
        with patch('subprocess.check_output', return_value='\n'.join(remote)):
            build['check_android_apk'](apk, 'remote', 'llvm-nm')
            with self.assertRaisesRegex(ValueError, 'export mismatch'):
                build['check_android_apk'](apk, 'full', 'llvm-nm')
        with patch('subprocess.check_output', return_value='\n'.join(full)):
            with self.assertRaisesRegex(ValueError, 'export mismatch'):
                build['check_android_apk'](apk, 'remote', 'llvm-nm')
        with zipfile.ZipFile(apk, 'a') as archive:
            archive.writestr('lib/x86_64/libnetgo_sdk.so', b'wrong target')
        with self.assertRaisesRegex(ValueError, 'one arm64'):
            build['check_android_apk'](apk, 'full', 'llvm-nm')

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

    def test_interrupted_tool_download_does_not_poison_cache(self):
        import io
        target = self.output / 'native.zip'
        class Interrupted(io.BytesIO):
            def read(self, size=-1):
                if self.tell(): raise OSError('connection interrupted')
                return super().read(size)
        with patch('urllib.request.urlopen', return_value=Interrupted(b'partial')) as request:
            with self.assertRaises(OSError):
                prepare['download']('https://example.invalid/native.zip', target)
            request.assert_called_once_with('https://example.invalid/native.zip', timeout=30)
        self.assertEqual(list(self.output.iterdir()), [])
        with patch('urllib.request.urlopen', return_value=io.BytesIO(b'complete')):
            prepare['download']('https://example.invalid/native.zip', target)
        self.assertEqual(target.read_bytes(), b'complete')

    def test_server_packages_build_only_their_role(self):
        server = build['build_server']
        for role, names, installer in (
            ('vps', ['netgoctl', 'netgo-relay'], 'install-vps.sh'),
            ('linux-server', ['netgoctl', 'netgo-server', 'netgo-helper', 'netgo-ddns', 'netgo-dns-hook'],
             'install-server.sh'),
        ):
            commands, web_builds, copies = [], [], []
            args = SimpleNamespace(target=role, arch='arm64', version='0.5.0')
            with self.subTest(role=role), patch.dict(server.__globals__,
                    run=lambda command, **_: commands.append(command),
                    web=lambda: web_builds.append(role),
                    package=lambda *_: nullcontext(self.output),
                    copy=lambda src, dest: copies.append((src, dest))):
                server(args)
                self.assertEqual(web_builds, [] if role == 'vps' else [role])
                self.assertEqual(len(commands), 1)
                command = commands[0]
                self.assertEqual(command[command.index('--profile') + 1], 'server')
                self.assertEqual('--no-default-features' in command, role == 'vps')
                self.assertEqual([command[i+1] for i, arg in enumerate(command) if arg == '--bin'], names)
                self.assertEqual([dest.name for _, dest in copies], names + [installer])
                for src, _ in copies[:-1]:
                    self.assertEqual(src.parent.parts[-2:], ('aarch64-unknown-linux-musl', 'server'))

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

    def test_mobile_distribution_replaces_old_sdk_set_only_after_success(self):
        args = SimpleNamespace(target='ios', arch='arm64', version='0.5.0+audit.1')
        output = self.output / 'ios-client'
        with build['distribution'](args, output) as folder:
            (folder / 'old-simulator.zip').write_bytes(b'old')
        previous = (output / 'SHA256SUMS').read_bytes()
        with self.assertRaises(RuntimeError), build['distribution'](args, output) as folder:
            (folder / 'incomplete.zip').write_bytes(b'partial')
            raise RuntimeError('device SDK failed')
        self.assertEqual((output / 'SHA256SUMS').read_bytes(), previous)
        with build['distribution'](args, output) as folder:
            (folder / 'device.zip').write_bytes(b'new')
        self.assertEqual({p.name for p in output.iterdir()}, {
            'device.zip', 'BUILDINFO.json', 'SHA256SUMS',
        })
        self.assertNotIn('old-simulator', (output / 'SHA256SUMS').read_text())

    def test_apple_marketing_version_omits_prerelease_and_metadata(self):
        import plistlib
        for selected in ('0.5.0+audit.1', '0.5.0-rc.2+audit.1'):
            self.assertEqual(marketing_version(selected), '0.5.0')
            project = create(self.output, self.output/'sdk.a', selected_version=selected)
            pbx = (project / 'project.pbxproj').read_text(encoding='utf-8')
            self.assertIn('"MARKETING_VERSION" = "0.5.0"', pbx)
            info = plistlib.loads((self.output / 'NetGo-Info.plist').read_bytes())
            self.assertEqual(info['NetGoBuildVersion'], selected)

    def test_macos_rejects_intel_architectures_from_arguments_and_environment(self):
        with patch('build_config.os.environ', {**os.environ, 'NETGO_ARCH': ''}):
            self.assertEqual(config('macos')['arch'], 'arm64')
            self.assertEqual(config('macos', arch='arm64')['arch'], 'arm64')
        for arch in ('x86_64', 'amd64', 'universal'):
            with self.subTest(arch=arch), self.assertRaisesRegex(ValueError, 'arm64'):
                config('macos', arch=arch)
            with patch('build_config.os.environ', {**os.environ, 'NETGO_ARCH': arch}):
                with self.assertRaisesRegex(ValueError, 'arm64'):
                    config('macos')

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
