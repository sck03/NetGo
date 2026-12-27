"""Prepare only the project-local native inputs required by Rust platform builds."""
import argparse
import hashlib
from pathlib import Path
import urllib.request
import zipfile
ROOT=Path(__file__).resolve().parents[1]
def download(url,target):
    target.parent.mkdir(parents=True,exist_ok=True)
    if not target.exists():urllib.request.urlretrieve(url,target)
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
def main():
    parser=argparse.ArgumentParser(description=__doc__);parser.add_argument('--native',action='store_true');args=parser.parse_args()
    if args.native:
        target=ROOT/'.tools/native-json/nlohmann/json.hpp';download('https://raw.githubusercontent.com/nlohmann/json/v3.12.0/single_include/nlohmann/json.hpp',target)
        expected='aaf127c04cb31c406e5b04a63f1ae89369fccde6d8fa7cdda1ed4f32dfc5de63'
        if hashlib.sha256(target.read_bytes()).hexdigest()!=expected:raise ValueError('JSON header checksum mismatch')
        import platform
        if platform.system()=='Windows':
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
if __name__=='__main__':main()
