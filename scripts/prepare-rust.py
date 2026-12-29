"""Prepare only the project-local native inputs required by Rust platform builds."""
import argparse
import hashlib
import shutil
from pathlib import Path
import tempfile
import urllib.request
import zipfile
ROOT=Path(__file__).resolve().parents[1]
def download(url,target):
    target=Path(target)
    target.parent.mkdir(parents=True,exist_ok=True)
    if not target.exists():
        with tempfile.TemporaryDirectory(dir=target.parent,prefix='.download-') as temporary:
            staged=Path(temporary)/target.name
            with urllib.request.urlopen(url,timeout=30) as source, staged.open('wb') as output:
                shutil.copyfileobj(source,output,length=64*1024)
            staged.replace(target)
    return target
def extract_windows_sdk(archive, destination):
    destination=Path(destination)
    with zipfile.ZipFile(archive) as payload:
        compilers=[entry for entry in payload.infolist() if '/bin/' in entry.filename.lower() and entry.filename.lower().endswith('/x64/fxc.exe')]
        if len(compilers)!=1:raise ValueError('Unexpected Windows SDK layout: fxc.exe')
        compiler=compilers[0]
        directory=compiler.filename.rsplit('/',1)[0].lower()
        libraries=[entry for entry in payload.infolist() if entry.filename.lower()==directory+'/d3dcompiler_47.dll']
        if len(libraries)!=1:raise ValueError('Unexpected Windows SDK layout: d3dcompiler_47.dll beside fxc.exe')
        destination.mkdir(parents=True,exist_ok=True)
        for name,entry in (('fxc.exe',compiler),('d3dcompiler_47.dll',libraries[0])):
            (destination/name).write_bytes(payload.read(entry))
def prepare_windows():
    version = '3.02'
    archive = download(
        f'https://www.nasm.us/pub/nasm/releasebuilds/{version}/win64/nasm-{version}-win64.zip',
        ROOT/f'.cache/toolchain/downloads/nasm-{version}.zip',
    )
    if hashlib.sha256(archive.read_bytes()).hexdigest() != '161d0bfaff53c2f9e9f3e69fd0672323ebabafd1268976a5cec11be92a19aee7':
        raise ValueError('NASM checksum mismatch')
    directory = ROOT/f'.tools/nasm-{version}'
    directory.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(archive) as payload:
        for name in ('nasm.exe', 'LICENSE'):
            (directory/name).write_bytes(payload.read(f'nasm-{version}/{name}'))
    fxc=ROOT/'.tools/windows-sdk/fxc.exe'
    if not fxc.is_file() or not (fxc.parent/'d3dcompiler_47.dll').is_file():
        sdk=download('https://api.nuget.org/v3-flatcontainer/microsoft.windows.sdk.cpp/10.0.28000.3231/microsoft.windows.sdk.cpp.10.0.28000.3231.nupkg',ROOT/'.cache/toolchain/downloads/windows-sdk.nupkg')
        extract_windows_sdk(sdk,fxc.parent)
    archive=ROOT/'.tools/wintun-0.14.1.zip'
    if not archive.exists():archive=download('https://www.wintun.net/builds/wintun-0.14.1.zip',ROOT/'.cache/toolchain/wintun-0.14.1.zip')
    expected='07c256185d6ee3652e09fa55c0b673e2624b565e02c4b9091c79ca7d2f24ef51'
    if hashlib.sha256(archive.read_bytes()).hexdigest()!=expected:raise ValueError('Wintun checksum mismatch')
    destination=ROOT/'.tools/wintun-package';destination.mkdir(parents=True,exist_ok=True)
    with zipfile.ZipFile(archive) as payload:
        for entry in payload.infolist():
            path=(destination/entry.filename).resolve()
            if not path.is_relative_to(destination.resolve()):raise ValueError('Invalid driver archive path')
            if entry.is_dir():path.mkdir(parents=True,exist_ok=True)
            else:path.parent.mkdir(parents=True,exist_ok=True);path.write_bytes(payload.read(entry))

def main():
    import platform
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--native', action='store_true')
    if parser.parse_args().native and platform.system() == 'Windows':
        prepare_windows()
if __name__=='__main__':main()
