"""Stage minimal runtime files and component license notices for the image."""
import json
from pathlib import Path
import shutil
import subprocess
import sys

from runtime_files import SERVER_BINARIES, SERVER_UPSTREAM


def stage(arch, destination):
    output = Path(destination)
    product = output / 'current'
    upstream = output / 'upstream'
    notices = output / 'licenses'
    for path in (product, upstream, notices):
        path.mkdir(parents=True)
    for name in (*SERVER_BINARIES, 'release.json', 'SHA256SUMS'):
        shutil.copy2(Path('dist') / ('linux-' + arch) / name, product / name)
    for name in SERVER_UPSTREAM:
        shutil.copy2(Path('dist') / ('upstream-linux-' + arch) / name, upstream / name)
    shutil.copy2('deploy/container/compose.yml', output / 'compose.yml')
    shutil.copy2('THIRD_PARTY_NOTICES.md', output / 'THIRD_PARTY_NOTICES.md')
    source = Path(subprocess.check_output([sys.executable, 'scripts/prepare-upstream.py', '--path-only'], text=True).strip())
    for component in ('management', 'combined', 'relay', 'signal'):
        shutil.copy2(source / component / 'LICENSE', notices / ('netbird-' + component + '.txt'))
    shutil.copy2(source / 'LICENSE', notices / 'netbird-client.txt')
    shutil.copy2(source.parent / 'dex/LICENSE', notices / 'dex.txt')
    lock = json.loads(Path('upstream/versions.lock.json').read_text())
    cache = Path(subprocess.check_output(['go', 'env', 'GOMODCACHE'], text=True).strip())
    for name, module in [('caddy', 'github.com/caddyserver/caddy/v2'), ('frp', 'github.com/fatedier/frp')]:
        shutil.copy2(cache / (module + '@v' + lock[name]['version']) / 'LICENSE', notices / (name + '.txt'))
    goroot = Path(subprocess.check_output(['go', 'env', 'GOROOT'], text=True).strip())
    shutil.copy2(goroot / 'LICENSE', notices / 'go.txt')
    shutil.copy2('upstream/versions.lock.json', output / 'versions.lock.json')


if __name__ == '__main__':
    stage(sys.argv[1], sys.argv[2])
