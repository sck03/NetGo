"""Install only checksum-pinned build toolchains inside the Docker build stage."""
import hashlib
import json
from pathlib import Path
import sys
import tarfile
import tempfile
import urllib.request


def install(architecture, output):
    lock = json.loads(Path('upstream/versions.lock.json').read_text())
    entries = lock['linux_toolchain_archives'][architecture]
    destination = Path(output)
    destination.mkdir(parents=True, exist_ok=True)
    for name in ('go', 'node'):
        record = entries[name]
        with tempfile.TemporaryDirectory(prefix='netgo-toolchain-') as temporary:
            archive = Path(temporary) / record['filename']
            with urllib.request.urlopen(record['url'], timeout=120) as response, archive.open('wb') as stream:
                digest = hashlib.sha256()
                while block := response.read(1024 * 1024):
                    digest.update(block)
                    stream.write(block)
            if digest.hexdigest() != record['sha256']:
                raise ValueError('Pinned toolchain checksum mismatch: ' + name)
            with tarfile.open(archive) as package:
                package.extractall(temporary, filter='data')
            source = Path(temporary) / ('go' if name == 'go' else record['filename'].removesuffix('.tar.xz'))
            source.rename(destination / name)


if __name__ == '__main__':
    install(sys.argv[1], sys.argv[2])
