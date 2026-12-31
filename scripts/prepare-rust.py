"""Prepare only the project-local native inputs required by Rust platform builds."""
import argparse
import hashlib
import shutil
from pathlib import Path
import tempfile
import urllib.request
import zipfile
ROOT=Path(__file__).resolve().parents[1]
WINDOWS_SDK_VERSION='10.0.28000.3231'
# Microsoft.Windows.SDK.CPP PackageHash (SHA512) from NuGet's official metadata.
WINDOWS_SDK_SHA512='f4ff1b1967c5a4ed9a00834256b93b5a0e3f2b35f804148c6eb80949f22ad6275aee931d880f31d483ef34a0b10a0ed541f1aa1b2ed9cf5db02be0b7b42e1cdb'

def verify_archive(archive, expected, label, algorithm='sha256'):
    with Path(archive).open('rb') as source:
        actual=hashlib.file_digest(source,algorithm).hexdigest()
    if actual!=expected:raise ValueError(f'{label} checksum mismatch')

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

def prepare_windows_sdk():
    destination=ROOT/'.tools/windows-sdk'
    installed=destination/'version.txt'
    if (installed.is_file() and installed.read_text(encoding='ascii').strip()==WINDOWS_SDK_VERSION
            and all((destination/name).is_file() for name in ('fxc.exe','d3dcompiler_47.dll'))):
        return
    filename=f'microsoft.windows.sdk.cpp.{WINDOWS_SDK_VERSION}.nupkg'
    sdk=download(
        f'https://api.nuget.org/v3-flatcontainer/microsoft.windows.sdk.cpp/{WINDOWS_SDK_VERSION}/{filename}',
        ROOT/f'.cache/toolchain/downloads/windows-sdk-{WINDOWS_SDK_VERSION}.nupkg',
    )
    verify_archive(sdk,WINDOWS_SDK_SHA512,'Windows SDK','sha512')
    extract_windows_sdk(sdk,destination)
    installed.write_text(WINDOWS_SDK_VERSION+'\n',encoding='ascii')

def prepare_windows():
    version = '3.02'
    archive = download(
        f'https://www.nasm.us/pub/nasm/releasebuilds/{version}/win64/nasm-{version}-win64.zip',
        ROOT/f'.cache/toolchain/downloads/nasm-{version}.zip',
    )
    verify_archive(archive,'161d0bfaff53c2f9e9f3e69fd0672323ebabafd1268976a5cec11be92a19aee7','NASM')
    directory = ROOT/f'.tools/nasm-{version}'
    directory.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(archive) as payload:
        for name in ('nasm.exe', 'LICENSE'):
            (directory/name).write_bytes(payload.read(f'nasm-{version}/{name}'))
    prepare_windows_sdk()
    archive=ROOT/'.tools/wintun-0.14.1.zip'
    if not archive.exists():archive=download('https://www.wintun.net/builds/wintun-0.14.1.zip',ROOT/'.cache/toolchain/wintun-0.14.1.zip')
    expected='07c256185d6ee3652e09fa55c0b673e2624b565e02c4b9091c79ca7d2f24ef51'
    verify_archive(archive,expected,'Wintun')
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
