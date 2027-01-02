"""Reject corrupt or mismatched Windows release artifacts without a Windows SDK."""
import hashlib
import json
from pathlib import Path
import runpy
import struct
import sys
import tempfile
import unittest
import warnings
import zipfile

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'scripts'))
VERIFY = runpy.run_path(str(ROOT / 'scripts/verify-windows-packages.py'))
COMMIT = 'ab' * 20
VERSION = '0.5.0'


def pe(machine=0x8664, magic=0x20B):
    dos = bytearray(64)
    dos[:2] = b'MZ'
    struct.pack_into('<I', dos, 60, 64)
    coff = struct.pack('<4sHHIIIHH', b'PE\0\0', machine, 1, 0, 0, 0, 112, 0x2)
    return bytes(dos) + coff + struct.pack('<H', magic) + bytes(110 + 40) + b'fixture'


class WindowsPackages(unittest.TestCase):
    def setUp(self):
        parent = ROOT / '.cache/tests/windows-packages'
        parent.mkdir(parents=True, exist_ok=True)
        temporary = tempfile.TemporaryDirectory(dir=parent)
        self.addCleanup(temporary.cleanup)
        self.output = Path(temporary.name)

    def members(self, remote=False):
        names = VERIFY['COMMON_FILES'] | ({'NetGoRemote.exe'} if remote else VERIFY['FULL_FILES'])
        members = {name: b'fixture' for name in names - {'SHA256SUMS'}}
        for name in members:
            if name.endswith(('.exe', '.dll')):
                members[name] = pe()
        members['BUILDINFO.json'] = json.dumps({
            'target': 'windows', 'version': VERSION, 'arch': 'amd64', 'backend': 'Rust',
            'protocol': 5, 'schema': 14, 'remote_wire_version': 12, 'source_commit': COMMIT,
        }).encode()
        return members

    def write(self, members, remote=False, *, manifest=None, extra=()):
        members = dict(members)
        members['SHA256SUMS'] = manifest if manifest is not None else ''.join(
            f'{hashlib.sha256(data).hexdigest()}  {name}\n' for name, data in sorted(members.items())
            if name != 'SHA256SUMS').encode()
        path = self.output / f'{"NetGoRemote" if remote else "NetGo"}-{VERSION}-windows-amd64.zip'
        with warnings.catch_warnings(), zipfile.ZipFile(path, 'w', zipfile.ZIP_STORED) as archive:
            warnings.simplefilter('ignore', UserWarning)
            for name, data in list(members.items()) + list(extra):
                archive.writestr(name, data)
        return path

    def verify(self, path, remote=False):
        return VERIFY['verify_archive'](path, remote=remote, selected_version=VERSION, commit=COMMIT)

    def test_complete_pair_reports_matching_desktop_and_all_pe_members(self):
        self.write(self.members())
        self.write(self.members(True), True)
        result = VERIFY['verify_packages'](self.output, VERSION, COMMIT)
        self.assertTrue(result['desktop_binaries_identical'])
        self.assertEqual(result['packages'][0]['amd64_pe'], ['NetGo.exe', 'netgo-agent.exe', 'wintun.dll'])
        self.assertEqual(result['packages'][1]['checksums'], len(self.members(True)))

    def test_different_desktop_binary_is_rejected_even_with_valid_manifest(self):
        self.write(self.members())
        remote = self.members(True)
        remote['NetGoRemote.exe'] += b'changed'
        self.write(remote, True)
        with self.assertRaisesRegex(ValueError, 'different desktop'):
            VERIFY['verify_packages'](self.output, VERSION, COMMIT)

    def test_path_aliases_and_traversal_are_rejected(self):
        # ZipFile normalizes backslashes while writing on Windows.
        with self.assertRaisesRegex(ValueError, 'Unsafe'):
            VERIFY['member_path']('folder\\outside')
        for name in ('../outside', '/outside', 'C:/outside',
                     'folder/../outside', 'folder//outside', 'folder/./outside', 'folder./outside'):
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, 'Unsafe'):
                self.verify(self.write(self.members(), extra=[(name, b'invalid')]))

    def test_duplicate_zip_names_are_rejected_case_insensitively(self):
        for name in ('NetGo.exe', 'netgo.EXE'):
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, 'duplicate ZIP'):
                self.verify(self.write(self.members(), extra=[(name, pe())]))

    def test_remote_package_rejects_full_only_payload(self):
        members = self.members(True)
        members['netgo-agent.exe'] = pe()
        with self.assertRaisesRegex(ValueError, 'unexpected'):
            self.verify(self.write(members, True), True)

    def test_manifest_coverage_duplicates_and_digest_are_checked(self):
        members = self.members()
        valid = ''.join(f'{hashlib.sha256(data).hexdigest()}  {name}\n' for name, data in members.items())
        missing = ''.join(line + '\n' for line in valid.splitlines() if not line.endswith('  NetGo.exe'))
        cases = [
            (missing, 'coverage'),
            (valid + '0' * 64 + '  absent.txt\n', 'coverage'),
            (valid + '0' * 64 + '  NetGo.exe\n', 'Duplicate'),
            (valid + '0' * 64 + '  NETGO.EXE\n', 'Duplicate'),
            (valid.replace(hashlib.sha256(members['NetGo.exe']).hexdigest(), '0' * 64), 'mismatch'),
        ]
        for manifest, error in cases:
            with self.subTest(error=error), self.assertRaisesRegex(ValueError, error):
                self.verify(self.write(members, manifest=manifest.encode()))

    def test_corrupt_member_crc_is_rejected(self):
        path = self.write(self.members())
        with zipfile.ZipFile(path) as archive:
            item = archive.getinfo('NetGo.exe')
        data = bytearray(path.read_bytes())
        name_length, extra_length = struct.unpack_from('<HH', data, item.header_offset + 26)
        data[item.header_offset + 30 + name_length + extra_length] ^= 1
        path.write_bytes(data)
        with self.assertRaises(zipfile.BadZipFile):
            self.verify(path)

    def test_every_executable_and_dll_must_be_amd64_pe32_plus(self):
        for name in ('NetGo.exe', 'netgo-agent.exe', 'wintun.dll'):
            for binary in (pe(0xAA64), pe(magic=0x10B), b'not a PE'):
                with self.subTest(name=name, binary=binary[:4]):
                    members = self.members()
                    members[name] = binary
                    with self.assertRaisesRegex(ValueError, 'PE'):
                        self.verify(self.write(members))

    def test_buildinfo_contract_and_expected_commit_are_checked(self):
        for key, wrong in [('target', 'linux-client'), ('version', '0.4.0'), ('arch', 'arm64'),
                           ('backend', 'Go'), ('protocol', 3), ('schema', 12), ('remote_wire_version', 10),
                           ('source_commit', 'cd' * 20)]:
            with self.subTest(key=key):
                members = self.members()
                metadata = json.loads(members['BUILDINFO.json'])
                metadata[key] = wrong
                members['BUILDINFO.json'] = json.dumps(metadata).encode()
                with self.assertRaisesRegex(ValueError, f'BUILDINFO {key}'):
                    self.verify(self.write(members))

    def test_duplicate_buildinfo_keys_are_rejected(self):
        members = self.members()
        members['BUILDINFO.json'] = members['BUILDINFO.json'][:-1] + b', "protocol": 5}'
        with self.assertRaisesRegex(ValueError, 'Duplicate BUILDINFO'):
            self.verify(self.write(members))


if __name__ == '__main__':
    unittest.main()
