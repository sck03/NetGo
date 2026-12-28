"""Build and package the Rust runtime and native platform adapters independently."""
from __future__ import annotations
import argparse
import hashlib
import json
import os
from pathlib import Path
import plistlib
import platform
import shutil
import subprocess
import urllib.request
import zipfile
from build_config import ARCHITECTURES, config, write_buildinfo

ROOT = Path(__file__).resolve().parents[1]
CACHE = ROOT / '.cache' / 'toolchain'
TARGET = CACHE / 'cargo-target'

def environment():
    env = dict(os.environ)
    for name, path in {'CARGO_HOME': CACHE/'cargo', 'CARGO_TARGET_DIR': TARGET, 'TEMP': CACHE/'tmp', 'TMP': CACHE/'tmp', 'TMPDIR': CACHE/'tmp', 'npm_config_cache': CACHE/'npm-cache', 'GRADLE_USER_HOME': CACHE/'gradle', 'ANDROID_USER_HOME': CACHE/'android-user'}.items():
        path.mkdir(parents=True, exist_ok=True)
        env[name] = str(path)
    if os.name == 'nt':
        compiler = ROOT/'.tools/windows-sdk/fxc.exe'
        if compiler.is_file(): env['GPUI_FXC_PATH'] = str(compiler)
    return env

ENV = environment()
def run(args, cwd=ROOT, extra=None):
    subprocess.run(list(map(str,args)), cwd=cwd, env={**ENV, **(extra or {})}, check=True)

def cargo(package, target=None, extra=None):
    command=['cargo','build','--locked','--release']
    for name in ([package] if isinstance(package,str) else package):command+=['-p',name]
    if target: command+=['--target',target]
    run(command, extra=extra)
    return TARGET/(target or ENV.get('CARGO_BUILD_TARGET',''))/'release'

def copy(source, target):
    source,target=Path(source),Path(target)
    if not source.is_file(): raise ValueError(f'Missing build output: {source}')
    target.parent.mkdir(parents=True,exist_ok=True)
    shutil.copy2(source,target)

def manifest(folder, args):
    folder=Path(folder)
    write_buildinfo(folder, args.target, args.version, args.arch)
    files=sorted(p for p in folder.rglob('*') if p.is_file() and p.name!='SHA256SUMS')
    with (folder/'SHA256SUMS').open('w', encoding='utf-8', newline='\n') as checksums:
        for path in files:
            with path.open('rb') as stream:
                digest = hashlib.file_digest(stream, 'sha256').hexdigest()
            checksums.write(f'{digest}  {path.relative_to(folder).as_posix()}\n')

def zip_folder(folder, output, *, root_name=None):
    with zipfile.ZipFile(output,'w',zipfile.ZIP_DEFLATED,compresslevel=9) as archive:
        for file in sorted(Path(folder).rglob('*')):
            if file.is_file():
                relative=file.relative_to(folder)
                archive.write(file,Path(root_name)/relative if root_name else relative)

def media(build, extra=()):
    run(['cmake','-S',ROOT/'packages/platform-media','-B',build,'-G','Ninja','-DCMAKE_BUILD_TYPE=Release',*extra])
    run(['cmake','--build',build,'--parallel','4'])
    return build

def web():
    run(['npm.cmd' if os.name=='nt' else 'npm','ci','--ignore-scripts'])
    run(['npm.cmd' if os.name=='nt' else 'npm','run','build'])

def rathole(arch):
    name='rathole-x86_64-unknown-linux-gnu.zip' if arch=='amd64' else 'rathole-aarch64-unknown-linux-musl.zip'
    folder=ROOT/'.tools/rathole'/arch
    output=folder/'rathole'
    if output.is_file(): return output
    folder.mkdir(parents=True,exist_ok=True)
    archive=CACHE/name
    urllib.request.urlretrieve(f'https://github.com/rathole-org/rathole/releases/download/v0.5.0/{name}',archive)
    with zipfile.ZipFile(archive) as payload:
        entries=[entry for entry in payload.infolist() if Path(entry.filename).name=='rathole' and not entry.is_dir()]
        if len(entries)!=1: raise ValueError('Invalid rathole release')
        output.write_bytes(payload.read(entries[0]))
    output.chmod(0o755)
    (folder/'SOURCE.json').write_text(json.dumps({'version':'0.5.0','url':f'https://github.com/rathole-org/rathole/releases/download/v0.5.0/{name}','sha256':hashlib.sha256(output.read_bytes()).hexdigest()},indent=2),encoding='utf-8')
    return output

def build_windows(args):
    binary=cargo(['netgo-desktop','netgo-core'])
    native=media(CACHE/'media-windows')
    for remote in (False,True):
        if args.remote_only and not remote: continue
        folder=ROOT/'dist'/('remote-windows-amd64' if remote else 'windows-client')
        folder.mkdir(parents=True,exist_ok=True)
        copy(binary/'netgo-desktop.exe',folder/('NetGoRemote.exe' if remote else 'NetGo.exe'))
        copy(native/'netgo_media.dll',folder/'netgo_media.dll')
        copy(ROOT/'THIRD_PARTY_NOTICES.md',folder/'THIRD_PARTY_NOTICES.md')
        if not remote:
            copy(binary/'netgo-agent.exe',folder/'netgo-agent.exe')
            drivers=list((ROOT/'.tools/wintun-package').rglob('amd64/wintun.dll'))
            if not drivers: raise ValueError('Prepare the official signed Wintun DLL in .tools/wintun-package')
            copy(drivers[0],folder/'wintun.dll')
            licenses=list((ROOT/'.tools/wintun-package').rglob('LICENSE.txt'))
            if licenses:copy(licenses[0],folder/'WINTUN-LICENSE.txt')
        manifest(folder, args)
        zip_folder(folder,ROOT/'dist'/f'NetGo{"Remote" if remote else ""}-{args.version}-windows-amd64.zip')

def linux_launcher(folder, remote):
    app_id = 'org.netgo.remote' if remote else 'org.netgo.client'
    binary = 'netgo-remote' if remote else 'netgo-desktop'
    title = 'NetGo Remote' if remote else 'NetGo'
    copy(ROOT/'assets/netgo.svg', folder/'share/icons/hicolor/scalable/apps'/f'{app_id}.svg')
    launcher = folder/'share/applications'/f'{app_id}.desktop'
    launcher.parent.mkdir(parents=True, exist_ok=True)
    launcher.write_text(
        f'[Desktop Entry]\nType=Application\nName={title}\nExec={binary}\nIcon={app_id}\n'
        f'StartupWMClass={app_id}\nTerminal=false\nCategories=Network;RemoteAccess;\n',
        encoding='utf-8',
    )

def build_linux(args):
    binary=cargo(['netgo-desktop','netgo-core'])
    native=media(CACHE/'media-linux')
    for remote in (False,True):
        if args.remote_only and not remote: continue
        folder=ROOT/'dist'/('remote-linux-amd64' if remote else 'linux-client')
        folder.mkdir(parents=True,exist_ok=True)
        copy(binary/'netgo-desktop',folder/('netgo-remote' if remote else 'netgo-desktop'))
        copy(native/'libnetgo_media.so',folder/'libnetgo_media.so')
        if not remote: copy(binary/'netgo-agent',folder/'netgo-agent')
        copy(ROOT/'THIRD_PARTY_NOTICES.md',folder/'THIRD_PARTY_NOTICES.md')
        linux_launcher(folder, remote)
        manifest(folder, args)
        zip_folder(folder,ROOT/'dist'/f'NetGo{"Remote" if remote else ""}-{args.version}-linux-client-{args.arch}.zip')

def build_server(args):
    web();target='x86_64-unknown-linux-musl' if args.arch=='amd64' else 'aarch64-unknown-linux-musl';binary=cargo('netgo-service',target,{'CC_'+target.replace('-','_'):'musl-gcc','CARGO_TARGET_'+target.replace('-','_').upper()+'_LINKER':'musl-gcc'})
    folder=ROOT/'dist'/('vps' if args.target=='vps' else 'linux-server')
    folder.mkdir(parents=True,exist_ok=True)
    names=['netgoctl','netgo-relay'] if args.target=='vps' else ['netgoctl','netgo-server','netgo-helper','netgo-ddns','netgo-dns-hook']
    for name in names: copy(binary/name,folder/name)
    copy(rathole(args.arch),folder/'rathole')
    for name in ('install-server.sh','install-vps.sh'): copy(ROOT/name,folder/name)
    copy(ROOT/'THIRD_PARTY_NOTICES.md',folder/'THIRD_PARTY_NOTICES.md')
    manifest(folder, args)
    zip_folder(folder,ROOT/'dist'/f'NetGo-{args.version}-{args.target}-{args.arch}.zip')

def build_macos(args):
    target='aarch64-apple-darwin' if args.arch=='arm64' else 'x86_64-apple-darwin'
    binary=cargo(['netgo-desktop','netgo-core'],target)
    native=media(CACHE/f'media-macos-{args.arch}',[f'-DCMAKE_OSX_ARCHITECTURES={args.arch}','-DCMAKE_OSX_DEPLOYMENT_TARGET=14.0'])
    executables = [binary/'netgo-desktop', native/'libnetgo_media.dylib']
    if not args.remote_only:
        executables.append(binary/'netgo-agent')
    for executable in executables:
        run(['xcrun', 'lipo', executable, '-verify_arch', args.arch])
    folder=ROOT/'dist/macos-client';folder.mkdir(parents=True,exist_ok=True)
    for remote in (False,True):
        if args.remote_only and not remote: continue
        name='NetGoRemote' if remote else 'NetGo';app=folder/(name+'.app');contents=app/'Contents';mac=contents/'MacOS';mac.mkdir(parents=True,exist_ok=True)
        copy(binary/'netgo-desktop',mac/name);copy(native/'libnetgo_media.dylib',mac/'libnetgo_media.dylib')
        if not remote: copy(binary/'netgo-agent',mac/'netgo-agent')
        copy(ROOT/'assets/netgo.icns',contents/'Resources/NetGo.icns')
        copy(ROOT/'THIRD_PARTY_NOTICES.md',contents/'Resources/THIRD_PARTY_NOTICES.md')
        (contents/'Info.plist').write_bytes(plistlib.dumps({
            'CFBundleExecutable': name, 'CFBundleIconFile': 'NetGo.icns',
            'CFBundleIdentifier': 'org.netgo.remote.mac' if remote else 'org.netgo.client.mac',
            'CFBundleName': name, 'CFBundlePackageType': 'APPL',
            'CFBundleShortVersionString': args.version.split('-',1)[0], 'CFBundleVersion': args.build_number,
            'LSMinimumSystemVersion': '14.0', 'NSHighResolutionCapable': True,
            'NSLocalNetworkUsageDescription': '连接您授权的远程设备。',
            'NSScreenCaptureUsageDescription': '在您开启共享后采集当前用户桌面。',
        }))
        manifest(app, args)
        zip_folder(app,folder/f'{name}-{args.version}-macos-{args.arch}.zip',root_name=app.name)

def build_android(args):
    sdk=Path(os.environ.get('ANDROID_HOME') or os.environ.get('ANDROID_SDK_ROOT') or ROOT/'.tools/android')
    ndk=Path(os.environ.get('ANDROID_NDK_ROOT') or sdk/'ndk/30.0.16248370')
    host='windows-x86_64' if os.name=='nt' else 'darwin-x86_64' if platform.system()=='Darwin' else 'linux-x86_64'
    tool=ndk/'toolchains/llvm/prebuilt'/host/'bin';compiler=tool/('aarch64-linux-android31-clang.cmd' if os.name=='nt' else 'aarch64-linux-android31-clang')
    if not compiler.is_file(): raise ValueError(f'Android NDK 30 is required: {compiler}')
    extra={'CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER':str(compiler),'CC_aarch64_linux_android':str(compiler),'AR_aarch64_linux_android':str(tool/'llvm-ar'),'ANDROID_NDK_HOME':str(ndk)}
    cargo('netgo-sdk','aarch64-linux-android',extra)
    command=ROOT/'apps/android'/('gradlew.bat' if os.name=='nt' else 'gradlew')
    run([command,'--no-daemon','--console=plain',f'-PnetgoVersion={args.version}',f'-PnetgoVersionCode={args.version_code}','assembleFullRelease','assembleRemoteRelease'],cwd=ROOT/'apps/android')
    folder=ROOT/'dist/android-client';folder.mkdir(parents=True,exist_ok=True)
    for flavor in ('full', 'remote'):
        release = ROOT/'apps/android/app/build/outputs/apk'/flavor/'release'
        packages = list(release.glob('*.apk'))
        if len(packages) != 1:
            raise ValueError(f'Expected one {flavor} release APK in {release}')
        copy(packages[0], folder/packages[0].name)
    manifest(folder, args)

def build_ios(args):
    from apple_project import check_ios_dependencies, create
    for kind in (['iphoneos','iphonesimulator'] if args.sdk=='both' else [args.sdk]):
        target='aarch64-apple-ios' if kind=='iphoneos' else 'aarch64-apple-ios-sim' if args.arch=='arm64' else 'x86_64-apple-ios'
        sysroot=subprocess.check_output(['xcrun','--sdk',kind,'--show-sdk-path'],text=True).strip()
        binary=cargo('netgo-sdk',target,{'SDKROOT':sysroot,'IPHONEOS_DEPLOYMENT_TARGET':'17.0'})
        build=CACHE/f'apple-bridge-{kind}-{args.arch}'
        arch = 'arm64' if target.startswith('aarch64') else 'x86_64'
        run(['cmake', '-S', ROOT/'apps/apple/Bridge', '-B', build, '-G', 'Ninja',
             '-DCMAKE_BUILD_TYPE=Release', f'-DCMAKE_OSX_SYSROOT={sysroot}',
             f'-DCMAKE_OSX_ARCHITECTURES={arch}', '-DCMAKE_OSX_DEPLOYMENT_TARGET=17.0'])
        run(['cmake','--build',build,'--parallel','4'])
        project=create(CACHE/f'ios-project-{kind}',build/'libnetgo-apple.a',binary/'libnetgo_sdk.a',selected_version=args.version,build_number=args.build_number)
        derived=CACHE/f'ios-derived-{kind}'
        run(['xcodebuild', '-project', project, '-scheme', 'NetGo', '-configuration', 'Release',
             '-sdk', kind, '-derivedDataPath', derived, 'CODE_SIGNING_ALLOWED=NO',
             f'ARCHS={arch}', 'ONLY_ACTIVE_ARCH=YES', 'build'])
        folder=ROOT/'dist/ios-client';folder.mkdir(parents=True,exist_ok=True)
        app=next((derived/'Build/Products').glob('Release-*/NetGo.app'))
        for executable in (app/'NetGo', app/'PlugIns/NetGoTunnel.appex/NetGoTunnel'):
            report = subprocess.check_output(['xcrun', 'otool', '-L', executable], env=ENV, text=True)
            check_ios_dependencies(report)
        zip_folder(app,folder/f'NetGo-{args.version}-{kind}-{args.arch}.zip',root_name=app.name)
    manifest(ROOT/'dist/ios-client', args)

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--target', required=True, choices=ARCHITECTURES)
    parser.add_argument('--arch')
    parser.add_argument('--version')
    parser.add_argument('--remote-only', action='store_true')
    parser.add_argument('--version-code', default='1')
    parser.add_argument('--build-number', default='1')
    parser.add_argument('--sdk', default='both', choices=['both','iphoneos','iphonesimulator'])
    parser.add_argument('--plan', action='store_true')
    args=parser.parse_args()
    try:
        vars(args).update(config(args.target, args.version, args.arch))
    except ValueError as error:
        parser.error(str(error))
    if args.plan: print(json.dumps(vars(args),indent=2));return
    (ROOT/'dist').mkdir(exist_ok=True)
    {'windows':build_windows,'linux-client':build_linux,'linux-server':build_server,'vps':build_server,'macos':build_macos,'android':build_android,'ios':build_ios}[args.target](args)
if __name__=='__main__': main()
