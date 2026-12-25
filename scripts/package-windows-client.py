#!/usr/bin/env python3
"""Package the Windows site client or the independent direct desktop client."""
import argparse
import importlib.util
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import zipfile
from build_config import config, write_buildinfo
from verification import sha256, verify_archive

ROOT = Path(__file__).resolve().parents[1]

def openssl_license():
    installed = ROOT / '.tools/openssl-native/LICENSE.txt'
    # Allow repackaging previously prepared workspaces without rebuilding.
    return installed if installed.is_file() else ROOT / '.tools/openssl-source/LICENSE.txt'

def sums(folder):
    files = [p for p in sorted(folder.rglob('*')) if p.is_file() and p != folder / 'SHA256SUMS']
    (folder / 'SHA256SUMS').write_text(''.join(sha256(p) + '  ' + p.relative_to(folder).as_posix() + '\n' for p in files), encoding='utf-8')

def archive(folder, output):
    sums(folder)
    with zipfile.ZipFile(output, 'w', zipfile.ZIP_DEFLATED) as z:
        for p in sorted(folder.rglob('*')):
            if p.is_file(): z.write(p, p.relative_to(folder).as_posix())
    verify_archive(output)

def package_remote(version, arch):
    # Use a fresh allowlisted tree: no VPN payload, local configuration or stale files.
    source = ROOT / f'dist/remote-windows-{arch}'
    exe = source / 'NetGoRemote.exe'
    metadata = json.loads(subprocess.check_output([str(exe), '--version'], text=True, timeout=10))
    if metadata != dict(product='remote', platform='windows', version=version, arch=arch):
        raise ValueError('Remote executable does not match build configuration')
    output = source / f'NetGoRemote-{version}-windows-{arch}.zip'
    with tempfile.TemporaryDirectory(prefix='remote-package-', dir=ROOT/'.cache') as temp:
        payload = Path(temp) / 'payload'
        payload.mkdir()
        shutil.copy2(exe, payload / exe.name)
        shutil.copy2(ROOT/'THIRD_PARTY_NOTICES.md', payload)
        shutil.copy2(openssl_license(), payload / 'OpenSSL-LICENSE.txt')
        shutil.copy2(ROOT/'docs/DIRECT.zh-CN.md', payload / 'README.md')
        staged = Path(temp) / output.name
        archive(payload, staged)
        staged.replace(output)
    (source/'SHA256SUMS').write_text(''.join(
        sha256(path) + '  ' + path.name + '\n' for path in (exe, output)), encoding='utf-8')
    print(output)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--version')
    parser.add_argument('--remote-only', action='store_true')
    parser.add_argument('--arch', default='amd64')
    parser.add_argument('--output', type=Path, default=ROOT / 'dist/windows-client')
    args = parser.parse_args(); build=config('windows',args.version,args.arch);args.version=build['version']
    if args.remote_only:
        return package_remote(args.version, args.arch)
    args.output.mkdir(parents=True, exist_ok=True)
    source = ROOT / 'dist/windows-amd64'
    required = ('NetGo.exe', 'netbird.exe', 'wintun.dll')
    for name in required:
        if not (source / name).is_file(): raise ValueError('missing Windows client artifact: ' + name)
    binary_version=json.loads(subprocess.check_output([str(source/'NetGo.exe'),'--version'],text=True))
    if binary_version != {'version':args.version,'platform':'windows','arch':args.arch}:raise ValueError('Windows executable version/architecture differs from package configuration')
    spec = importlib.util.spec_from_file_location('installer', ROOT / 'scripts/build-installer.py')
    installer = importlib.util.module_from_spec(spec); spec.loader.exec_module(installer)
    cache = ROOT / '.cache'; cache.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='windows-client-package-', dir=cache) as temporary:
        temporary = Path(temporary); payload = temporary / 'payload'; (payload / 'bin').mkdir(parents=True)
        for name in required: shutil.copy2(source / name, payload / 'bin' / name)
        sums(payload / 'bin')
        for name in ('install-client.ps1', 'THIRD_PARTY_NOTICES.md'): shutil.copy2(ROOT / name, payload / name)
        shutil.copytree(ROOT / 'deploy/windows', payload / 'deploy/windows')
        (payload / 'licenses').mkdir()
        prepared = Path(subprocess.check_output([shutil.which('python') or 'python', '-B', str(ROOT / 'scripts/prepare-upstream.py'), '--path-only'], text=True).strip())
        goroot=Path(subprocess.check_output(['go','env','GOROOT'],text=True).strip())
        for file, name in [(prepared / 'LICENSE', 'netbird.txt'), (openssl_license(), 'openssl.txt'), (ROOT / '.tools/wintun-package/wintun/LICENSE.txt', 'wintun.txt'),(goroot/'LICENSE','go.txt')]:
            if not file.is_file(): raise ValueError('license material missing: ' + str(file))
            shutil.copy2(file, payload / 'licenses' / name)
        setup = args.output / f'NetGo-{args.version}-windows-{args.arch}-Setup.exe'
        installer.build(payload, setup, temporary / 'installer',selected_version=args.version)
        subprocess.run([str(setup), '--check'], check=True)
        portable = temporary / 'portable'; portable.mkdir(); shutil.copy2(source / 'NetGo.exe', portable / 'NetGo.exe')
        (portable / 'netgo-portable.json').write_text('{"schema":1,"data":"data","credentials":"Windows Credential Manager"}\n', encoding='utf-8')
        network = temporary / 'network'; (network / 'bin').mkdir(parents=True)
        for name in ('netbird.exe', 'wintun.dll'): shutil.copy2(source / name, network / 'bin' / name)
        sums(network / 'bin'); shutil.copy2(ROOT / 'install-client.ps1', network / 'install-client.ps1'); shutil.copytree(ROOT / 'deploy/windows', network / 'deploy/windows')
        (portable / '.netgo').mkdir(); helper = portable / '.netgo/NetGo-Network-Setup.exe'
        installer.build(network, helper, temporary / 'network-installer', network_only=True,selected_version=args.version)
        subprocess.run([str(helper), '--check'], check=True)
        shutil.copytree(payload / 'licenses', portable / 'licenses'); shutil.copy2(payload / 'THIRD_PARTY_NOTICES.md', portable / 'THIRD_PARTY_NOTICES.md')
        (portable / 'README.txt').write_text('NetGo Windows 绿色版\n\n双击 NetGo.exe。主界面、连接后台与远控由同一程序内部运行，无需分别打开多个 EXE。\n独立直连可从菜单或 NetGo.exe --direct 进入，不需要登录站点或安装网络服务。\n首次 VPN 连接需要一次管理员授权，客户端会调用 .netgo 内的网络服务准备程序。\n站点设置在 data 内，设备密钥由本机 Windows Credential Manager 保存。\n本开发包不代表五平台或全部远控设备验收完成。\n', encoding='utf-8-sig')
        archive(portable, args.output / f'NetGo-{args.version}-windows-{args.arch}-portable.zip')
    write_buildinfo(args.output,'windows',args.version,args.arch,entry='NetGo.exe')
    sums(args.output)
    print(json.dumps({'platform':'windows','version':args.version,'entry':'NetGo.exe','output':str(args.output)}, ensure_ascii=False))

if __name__ == '__main__': main()
