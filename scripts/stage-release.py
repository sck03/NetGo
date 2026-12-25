"""Stage an explicit platform asset list, separate from logs and raw App folders."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import stat
import tarfile
import zipfile
from build_config import ROOT, config, source_commit
from verification import sha256 as checksum, verify_archive

def archive_check(path):
    def safe(name):
        parts=Path(name.replace('\\','/')).parts
        if name.startswith('/') or '\\' in name or ':' in name or '..' in parts:
            raise ValueError('归档路径不安全')
        if name.endswith(('.py','.key','.db','.sqlite','.a','.o')) or any(p in ('.cache','.git','node_modules') for p in parts):
            raise ValueError('运行包包含开发文件或私有运行数据')
    if path.suffix in ('.zip','.apk','.ipa'):
        with zipfile.ZipFile(path) as archive:
            names=set()
            for item in archive.infolist():
                safe(item.filename)
                if item.filename in names or stat.S_ISLNK(item.external_attr >> 16): raise ValueError('重复归档条目或链接')
                names.add(item.filename)
            if path.name.startswith('NetGoRemote-') and '-windows-' in path.name:
                allowed = {'NetGoRemote.exe', 'README.md', 'THIRD_PARTY_NOTICES.md', 'OpenSSL-LICENSE.txt', 'SHA256SUMS'}
                if names != allowed: raise ValueError('独立直连包文件清单不符')
                verify_archive(path, {'NetGoRemote.exe': checksum(path.with_name('NetGoRemote.exe'))})
            elif path.name.startswith('NetGoRemote-') and '-macos-' in path.name:
                if 'NetGoRemote.app/Contents/MacOS/NetGoRemote' not in names or any(
                    name != 'SHA256SUMS' and not name.startswith('NetGoRemote.app/') for name in names):
                    raise ValueError('macOS 独立远控包文件清单不符')
                if any(Path(name).name in ('netbird','netgo-client-service','install-network.sh') for name in names):
                    raise ValueError('macOS 独立远控包包含 VPN 组件')
                verify_archive(path, {'NetGoRemote.app/Contents/MacOS/NetGoRemote': checksum(path.parent/'NetGoRemote.app/Contents/MacOS/NetGoRemote')})
            elif archive.testzip() is not None: raise ValueError('归档 CRC 检查失败')
    elif path.name.endswith('.tar.gz'):
        with tarfile.open(path, 'r:gz') as archive:
            names=set()
            for item in archive:
                safe(item.name)
                if item.name in names or not (item.isfile() or item.isdir()): raise ValueError('重复或特殊归档条目')
                names.add(item.name)
            if '-remote-linux-' in path.name:
                folder = 'remote-linux-amd64/'
                files = {'netgo-remote', 'netgo-remote.desktop', 'THIRD_PARTY_NOTICES.md', 'README.md'}
                if names != {folder + name for name in files | {'SHA256SUMS'}}:
                    raise ValueError('Linux 独立直连包文件清单不符')
                with archive.extractfile(folder + 'SHA256SUMS') as manifest:
                    lines = manifest.read().decode('utf-8').splitlines()
                expected = {}
                for line in lines:
                    digest, separator, name = line.partition('  ')
                    if not separator or name not in files or name in expected or len(digest) != 64:
                        raise ValueError('Linux 独立直连包摘要清单无效')
                    expected[name] = digest
                if expected.keys() != files:
                    raise ValueError('Linux 独立直连包缺少文件摘要')
                for name, digest in expected.items():
                    with archive.extractfile(folder + name) as source:
                        if hashlib.file_digest(source, 'sha256').hexdigest() != digest:
                            raise ValueError('Linux 独立直连包摘要不符：' + name)
                if expected['netgo-remote'] != checksum(path.parent / 'remote-linux-amd64/netgo-remote'):
                    raise ValueError('Linux 独立直连包与构建程序不符')

def assets(data, root=ROOT):
    target, version, arch = data['target'], data['version'], data['arch']
    prefix=f'NetGo-{version}'
    table={
        'windows': [
            (f'dist/windows-client/{prefix}-windows-{arch}-Setup.exe', None),
            (f'dist/windows-client/{prefix}-windows-{arch}-portable.zip', None),
            (f'dist/remote-windows-{arch}/NetGoRemote-{version}-windows-{arch}.zip', None),
            ('dist/windows-client/BUILDINFO.json', 'BUILDINFO'),
        ],
        'linux-client': [('dist/'+prefix+'-linux-client-'+arch+'.tar.gz',None),
                         ('dist/'+prefix+'-remote-linux-'+arch+'.tar.gz',None),
                         ('dist/linux-desktop-amd64/BUILDINFO.json','BUILDINFO')],
        'linux-server': [('dist/linux-server/'+prefix+'-linux-'+arch+'.zip',None),('dist/linux-server/netgo-server-installer-linux-'+arch,None),('dist/linux-server/BUILDINFO-server.json','BUILDINFO'),('dist/linux-server/SBOM-server.cdx.json','SBOM.cdx')],
        'vps': [('dist/vps-package/'+prefix+'-vps-linux-'+arch+'.zip',None),('dist/vps-package/netgo-vps-installer-linux-'+arch,None),('dist/vps-package/BUILDINFO-vps.json','BUILDINFO')],
        'android': [(f'dist/android-client/{product}-{version}-android-{arch}-{kind}.apk', None)
                    for product in ('NetGo', 'NetGoRemote') for kind in ('debug', 'unsigned')]
                   + [('dist/android-client/BUILDINFO.json', 'BUILDINFO')],
        'macos': [('dist/macos-client/'+prefix+'-macos-'+arch+'.zip',None),
                  ('dist/remote-macos-'+arch+'/NetGoRemote-'+version+'-macos-'+arch+'.zip',None),
                  ('dist/macos-client/BUILDINFO.json','BUILDINFO'),
                  ('dist/remote-macos-'+arch+'/BUILDINFO.json','REMOTE-BUILDINFO')],
        'ios': [('dist/ios-client/BUILDINFO.json','BUILDINFO')],
    }
    if target=='ios':
        if data['sdk'] in ('both','iphonesimulator'):table[target].append(('dist/ios-client/'+prefix+'-ios-'+arch+'-simulator.zip',None))
        if data['sdk'] in ('both','iphoneos'):table[target].append(('dist/ios-client/'+prefix+'-ios-'+arch+'-unsigned.ipa',None))
    result=[]
    for relative, kind in table[target]:
        path=Path(root)/relative
        if not path.is_file() or path.is_symlink():raise ValueError('缺少已构建的平台文件：'+relative)
        if any(parent.is_symlink() for parent in path.parents if parent!=Path(root) and Path(root) in parent.parents):raise ValueError('产物路径包含链接')
        name=path.name if kind is None else f"{prefix}-{target}-{arch}-{data['sdk']}-{kind}.json"
        if kind and kind.endswith('BUILDINFO'):
            info=json.loads(path.read_text(encoding='utf-8-sig'))
            if info.get('version')!=version:raise ValueError('构建信息与请求版本不符')
        archive_check(path)
        result.append((path,name))
    return result

def stage(data, output, root=ROOT, commit=None):
    config(data['target'],data['version'],data['arch'])
    chosen=assets(data,root)
    commit=commit or source_commit(require_git=True)
    if os.environ.get('GITHUB_SHA') and os.environ['GITHUB_SHA']!=commit:raise ValueError('构建提交与工作流提交不符')
    output=Path(output)
    if output.exists() and any(output.iterdir()):raise ValueError('发布暂存目录非空，请保留已有产物并选择新目录')
    output.mkdir(parents=True,exist_ok=True)
    entries=[]
    for source,name in chosen:
        target=output/name;shutil.copy2(source,target)
        digest=checksum(target)
        entries.append({'name':name,'sha256':digest,'bytes':target.stat().st_size})
        sidecar=output/(name+'.sha256');sidecar.write_text(digest+'  '+name+'\n',encoding='utf-8')
        entries.append({'name':sidecar.name,'sha256':checksum(sidecar),'bytes':sidecar.stat().st_size})
    manifest={'schema':1,**data,'commit':commit,'assets':entries}
    (output/'release-manifest.json').write_text(json.dumps(manifest,ensure_ascii=False,indent=2)+'\n',encoding='utf-8')
    return manifest

def main():
    from ci_metadata import resolve
    parser=argparse.ArgumentParser(description=__doc__);parser.add_argument('--target',required=True);parser.add_argument('--output',type=Path,default=ROOT/'dist/release-payload');args=parser.parse_args()
    # Build jobs receive normalized values from prepare rather than raw inputs.
    env=dict(os.environ,NETGO_REQUESTED_VERSION=os.environ.get('NETGO_VERSION',''),NETGO_REQUESTED_ARCH=os.environ.get('NETGO_ARCH',''))
    try:result=stage(resolve(args.target,env),args.output)
    except (ValueError,KeyError) as error:parser.error(str(error))
    print(json.dumps({'target':result['target'],'version':result['version'],'arch':result['arch'],'assets':[x['name'] for x in result['assets']]},ensure_ascii=False))

if __name__=='__main__':main()
