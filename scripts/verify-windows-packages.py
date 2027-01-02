"""Verify the full and remote Windows release ZIPs without extracting them.

Example: python -B scripts/verify-windows-packages.py --version 0.5.0 --commit <HEAD>
"""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import re
import struct
import zipfile

from build_config import model_contract, version

ROOT = Path(__file__).resolve().parents[1]
COMMON_FILES = {
    'BUILDINFO.json', 'SHA256SUMS', 'THIRD_PARTY_NOTICES.md',
    'LIBAOM-LICENSE.txt', 'LIBAOM-PATENTS.txt',
    'install-client.ps1', 'uninstall-client.ps1',
}
FULL_FILES = {
    'NetGo.exe', 'netgo-agent.exe', 'wintun.dll', 'network-service.ps1',
    'WINTUN-LICENSE.txt', 'WINTUN-README.md',
}


def member_path(name: str, *, directory=False) -> str:
    """Reject names that alias another path or leave a Windows extraction root."""
    value = name[:-1] if directory and name.endswith('/') else name
    parts = value.split('/')
    if (not value or '\\' in value or ':' in value or '\0' in value
            or any(part in ('', '.', '..') or part.endswith((' ', '.')) for part in parts)):
        raise ValueError(f'Unsafe ZIP or manifest path: {name!r}')
    return value


def manifest_entries(data: bytes) -> dict[str, str]:
    entries, seen = {}, set()
    for line in data.decode('utf-8').splitlines():
        match = re.fullmatch(r'([0-9a-fA-F]{64})  (.+)', line)
        if match is None:
            raise ValueError(f'Invalid SHA256SUMS record: {line!r}')
        digest, name = match.groups()
        member_path(name)
        if name.casefold() in seen:
            raise ValueError(f'Duplicate SHA256SUMS path: {name!r}')
        seen.add(name.casefold())
        entries[name] = digest.lower()
    return entries


def json_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f'Duplicate BUILDINFO key: {key!r}')
        result[key] = value
    return result


def check_pe(archive: zipfile.ZipFile, item: zipfile.ZipInfo):
    with archive.open(item) as stream:
        dos = stream.read(64)
        if len(dos) != 64 or dos[:2] != b'MZ':
            raise ValueError(f'{item.filename}: missing DOS/PE header')
        offset, = struct.unpack_from('<I', dos, 60)
        if offset < 64 or offset > item.file_size - 26:
            raise ValueError(f'{item.filename}: invalid PE header offset')
        stream.seek(offset)
        header = stream.read(26)
        if len(header) != 26 or header[:4] != b'PE\0\0':
            raise ValueError(f'{item.filename}: missing PE signature')
        machine, sections, _, _, _, optional_size, flags, magic = struct.unpack_from('<HHIIIHHH', header, 4)
        if machine != 0x8664 or magic != 0x20B:
            raise ValueError(f'{item.filename}: expected AMD64 PE32+, got machine={machine:#x}, magic={magic:#x}')
        if not sections or optional_size < 112 or not flags & 0x2:
            raise ValueError(f'{item.filename}: invalid executable PE header')
        if offset + 24 + optional_size + sections * 40 > item.file_size:
            raise ValueError(f'{item.filename}: truncated PE headers')


def verify_archive(path: Path, *, remote: bool, selected_version: str, commit: str) -> dict:
    desktop = 'NetGoRemote.exe' if remote else 'NetGo.exe'
    expected_files = COMMON_FILES | ({desktop} if remote else FULL_FILES)
    with zipfile.ZipFile(path) as archive:
        files, seen = {}, set()
        for item in archive.infolist():
            name = member_path(item.orig_filename, directory=item.is_dir())
            if name.casefold() in seen:
                raise ValueError(f'{path.name}: duplicate ZIP path: {name!r}')
            seen.add(name.casefold())
            if item.is_dir():
                raise ValueError(f'{path.name}: unexpected directory ZIP member: {name!r}')
            if item.flag_bits & 1 or (item.external_attr >> 16) & 0o170000 == 0o120000:
                raise ValueError(f'{path.name}: encrypted or symbolic link member: {name!r}')
            files[name] = item
        if set(files) != expected_files:
            raise ValueError(f'{path.name}: package files differ; missing={sorted(expected_files - files.keys())}, '
                             f'unexpected={sorted(files.keys() - expected_files)}')

        # Reading every member to EOF checks its ZIP CRC as well as the SHA-256 digest.
        actual = {}
        for name, item in files.items():
            with archive.open(item) as stream:
                actual[name] = hashlib.file_digest(stream, 'sha256').hexdigest()
        declared = manifest_entries(archive.read(files['SHA256SUMS']))
        payload = set(files) - {'SHA256SUMS'}
        if set(declared) != payload:
            raise ValueError(f'{path.name}: SHA256SUMS coverage differs; missing={sorted(payload - declared.keys())}, '
                             f'unexpected={sorted(declared.keys() - payload)}')
        for name, digest in declared.items():
            if digest != actual[name]:
                raise ValueError(f'{path.name}: SHA256SUMS mismatch: {name}')

        metadata = json.loads(archive.read(files['BUILDINFO.json']), object_pairs_hook=json_object)
        expected = {
            'target': 'windows', 'version': selected_version, 'arch': 'amd64', 'backend': 'Rust',
            **model_contract(), 'source_commit': commit,
        }
        if not isinstance(metadata, dict):
            raise ValueError(f'{path.name}: BUILDINFO must be a JSON object')
        for key, value in expected.items():
            if metadata.get(key) != value:
                raise ValueError(f'{path.name}: BUILDINFO {key}: expected {value!r}, got {metadata.get(key)!r}')

        pe_files = sorted(name for name in files if name.lower().endswith(('.exe', '.dll')))
        for name in pe_files:
            check_pe(archive, files[name])
    with path.open('rb') as stream:
        zip_sha256 = hashlib.file_digest(stream, 'sha256').hexdigest()
    return {
        'path': str(path.resolve()), 'zip_sha256': zip_sha256, 'files': len(files),
        'crc': 'passed', 'checksums': len(declared), 'amd64_pe': pe_files,
        'desktop_sha256': actual[desktop], 'buildinfo': metadata,
    }


def verify_packages(folder: Path, selected_version: str, commit: str) -> dict:
    if re.fullmatch(r'(?:[0-9a-f]{40}|[0-9a-f]{64})', commit) is None:
        raise ValueError('--commit must be the complete lowercase Git commit ID')
    selected_version = version(selected_version)
    results = [verify_archive(
        Path(folder) / f'{name}-{selected_version}-windows-amd64.zip',
        remote=remote, selected_version=selected_version, commit=commit,
    ) for name, remote in [('NetGo', False), ('NetGoRemote', True)]]
    if results[0]['desktop_sha256'] != results[1]['desktop_sha256']:
        raise ValueError('The full and remote packages contain different desktop executables')
    return {'version': selected_version, 'source_commit': commit,
            'desktop_binaries_identical': True, 'packages': results}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--dist', type=Path, default=ROOT / 'dist')
    parser.add_argument('--version', required=True)
    parser.add_argument('--commit', required=True)
    args = parser.parse_args()
    try:
        result = verify_packages(args.dist, args.version, args.commit)
    except (OSError, ValueError, RuntimeError, zipfile.BadZipFile) as error:
        parser.exit(1, f'Package verification failed: {error}\n')
    print(json.dumps(result, ensure_ascii=False, indent=2))


if __name__ == '__main__':
    main()
