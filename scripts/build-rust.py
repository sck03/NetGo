"""Build Rust services, native applications and their distribution packages."""
from __future__ import annotations
import argparse
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import plistlib
import platform
import shutil
import subprocess
import tempfile
import tomllib
import zipfile
from build_config import ARCHITECTURES, config, marketing_version, write_buildinfo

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
        env['PATH'] = str(ROOT/'.tools/nasm-3.02') + os.pathsep + env['PATH']
    return env

ENV = environment()
def run(args, cwd=ROOT, extra=None):
    subprocess.run(list(map(str,args)), cwd=cwd, env={**ENV, **(extra or {})}, check=True)

def cargo(package, target=None, extra=None, *, profile="release", bins=(), default_features=True):
    command = ['cargo', 'build', '--locked', '--profile', profile]
    for name in ([package] if isinstance(package, str) else package):
        command += ['-p', name]
    if target:
        command += ['--target', target]
    if not default_features:
        command.append('--no-default-features')
    for binary in bins:
        command += ['--bin', binary]
    run(command, extra=extra)
    return TARGET / (target or ENV.get('CARGO_BUILD_TARGET', '')) / profile

def copy(source, target):
    source,target=Path(source),Path(target)
    if not source.is_file(): raise ValueError(f'Missing build output: {source}')
    target.parent.mkdir(parents=True,exist_ok=True)
    shutil.copy2(source,target)

def manifest(folder, args, *, metadata=None):
    folder=Path(folder)
    metadata = metadata or folder
    write_buildinfo(metadata, args.target, args.version, args.arch)
    files=sorted(p for p in folder.rglob('*') if p.is_file() and p.name!='SHA256SUMS')
    with (metadata/'SHA256SUMS').open('w', encoding='utf-8', newline='\n') as checksums:
        for path in files:
            with path.open('rb') as stream:
                digest = hashlib.file_digest(stream, 'sha256').hexdigest()
            checksums.write(f'{digest}  {path.relative_to(folder).as_posix()}\n')

def zip_folder(folder, output, *, root_name=None):
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output.parent) as temp:
        staged = Path(temp) / output.name
        with zipfile.ZipFile(staged, 'w', zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
            for file in sorted(Path(folder).rglob('*')):
                if file.is_file():
                    relative = file.relative_to(folder)
                    archive.write(file, Path(root_name) / relative if root_name else relative)
        staged.replace(output)


def notices(destination, *, libaom=False):
    copy(ROOT / 'THIRD_PARTY_NOTICES.md', destination / 'THIRD_PARTY_NOTICES.md')
    if libaom:
        with (ROOT / 'Cargo.lock').open('rb') as lock:
            packages = tomllib.load(lock)['package']
        version, = (p['version'] for p in packages if p['name'] == 'libaom-sys')
        registry = Path(ENV['CARGO_HOME']) / 'registry/src'
        vendor = next(registry.glob(f'*/libaom-sys-{version}/vendor'), None)
        if vendor is None:
            raise ValueError(f'Missing libaom notices for libaom-sys {version}')
        for name in ('LICENSE', 'PATENTS'):
            copy(vendor / name, destination / f'LIBAOM-{name}.txt')


@contextmanager
def package(args, output, *, bundle=None):
    """Only files staged for this build may enter the manifest and ZIP."""
    with tempfile.TemporaryDirectory(dir=CACHE, prefix='package-') as temp:
        folder = Path(temp)
        metadata = folder / 'Contents/Resources' if bundle else folder
        notices(metadata, libaom=args.target in ('windows', 'macos'))
        yield folder
        manifest(folder, args, metadata=metadata)
        zip_folder(folder, output, root_name=bundle)


@contextmanager
def distribution(args, output):
    """Publish only this invocation's mobile artifacts; retain the last good set on failure."""
    output = Path(output)
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output.parent, prefix='.release-') as temp:
        folder = Path(temp) / 'current'
        folder.mkdir()
        yield folder
        manifest(folder, args)
        previous = Path(temp) / 'previous'
        if output.exists():
            output.replace(previous)
        try:
            folder.replace(output)
        except OSError:
            if previous.exists():
                previous.replace(output)
            raise

def web():
    run(['npm.cmd' if os.name=='nt' else 'npm','ci','--ignore-scripts'])
    run(['npm.cmd' if os.name=='nt' else 'npm','run','build'])

def desktop_packages(args, target=None, extra=None):
    crates = ['netgo-desktop']
    if not args.remote_only:
        crates.append('netgo-core')
    binary = cargo(crates, target, extra)
    for remote in ([True] if args.remote_only else [False, True]):
        name = 'NetGoRemote' if remote else 'NetGo'
        yield binary, remote, name, f'{name}-{args.version}-{args.target}-{args.arch}.zip'


def build_windows(args):
    for binary, remote, name, output in desktop_packages(args):
        with package(args, ROOT / 'dist' / output) as folder:
            copy(binary / 'netgo-desktop.exe', folder / f'{name}.exe')
            for script in ('install-client.ps1', 'uninstall-client.ps1'):
                copy(ROOT / script, folder / script)
            if not remote:
                copy(ROOT / 'network-service.ps1', folder / 'network-service.ps1')
                copy(binary / 'netgo-agent.exe', folder / 'netgo-agent.exe')
                wintun = ROOT / '.tools/wintun-package/wintun'
                copy(wintun / 'bin/amd64/wintun.dll', folder / 'wintun.dll')
                for filename in ('LICENSE.txt', 'README.md'):
                    copy(wintun / filename, folder / f'WINTUN-{filename}')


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
    for binary, remote, _, output in desktop_packages(args):
        with package(args, ROOT / 'dist' / output) as folder:
            copy(binary / 'netgo-desktop', folder / ('netgo-remote' if remote else 'netgo-desktop'))
            if not remote:
                copy(binary / 'netgo-agent', folder / 'netgo-agent')
            linux_launcher(folder, remote)


def build_server(args):
    vps = args.target == 'vps'
    if not vps:
        web()
    names = ['netgoctl', 'netgo-relay'] if vps else [
        'netgoctl', 'netgo-server', 'netgo-helper', 'netgo-ddns', 'netgo-dns-hook',
    ]
    target = 'x86_64-unknown-linux-musl' if args.arch == 'amd64' else 'aarch64-unknown-linux-musl'
    suffix = target.replace('-', '_')
    binary = cargo('netgo-service', target, {
        f'CC_{suffix}': 'musl-gcc', f'CARGO_TARGET_{suffix.upper()}_LINKER': 'musl-gcc',
    }, profile='server', bins=names, default_features=not vps)
    installer = 'install-vps.sh' if vps else 'install-server.sh'
    output = ROOT / 'dist' / f'NetGo-{args.version}-{args.target}-{args.arch}.zip'
    with package(args, output) as folder:
        for name in names:
            copy(binary / name, folder / name)
        copy(ROOT / installer, folder / installer)


def build_macos(args):
    target = 'aarch64-apple-darwin'
    for binary, remote, name, output in desktop_packages(args, target, {'MACOSX_DEPLOYMENT_TARGET': '14.0'}):
        with package(args, ROOT / 'dist/macos-client' / output, bundle=f'{name}.app') as app:
            contents = app / 'Contents'
            executables = {'netgo-desktop': name}
            if not remote:
                executables['netgo-agent'] = 'netgo-agent'
            for source, destination in executables.items():
                run(['xcrun', 'lipo', binary / source, '-verify_arch', args.arch])
                copy(binary / source, contents / 'MacOS' / destination)
            copy(ROOT / 'assets/netgo.icns', contents / 'Resources/NetGo.icns')
            (contents / 'Info.plist').write_bytes(plistlib.dumps({
                'CFBundleExecutable': name, 'CFBundleIconFile': 'NetGo.icns',
                'CFBundleIdentifier': 'org.netgo.remote.mac' if remote else 'org.netgo.client.mac',
                'CFBundleName': name, 'CFBundlePackageType': 'APPL',
                'CFBundleShortVersionString': marketing_version(args.version), 'CFBundleVersion': args.build_number,
                'NetGoBuildVersion': args.version,
                'LSMinimumSystemVersion': '14.0', 'NSHighResolutionCapable': True,
                'NSLocalNetworkUsageDescription': '连接您授权的远程设备。',
                'NSScreenCaptureUsageDescription': '在您开启共享后采集当前用户桌面。',
            }))


def android_exports(flavor):
    from native_contracts import kotlin_natives
    exports = set()
    for source in ('main', flavor):
        for path in (ROOT/'apps/android/app/src'/source).rglob('*.kt'):
            text = path.read_text(encoding='utf-8')
            if 'external fun' in text:
                exports.update(kotlin_natives(text))
    return exports


def check_android_apk(package, flavor, nm):
    # Validate the packaged, stripped library. Checking the shared Cargo output
    # before Gradle runs would miss a stale source set or the wrong flavor.
    name = 'lib/arm64-v8a/libnetgo_sdk.so'
    with zipfile.ZipFile(package) as archive, tempfile.TemporaryDirectory(dir=CACHE/'tmp') as tmp:
        if [entry for entry in archive.namelist() if entry.endswith('/libnetgo_sdk.so')] != [name]:
            raise ValueError(f'Expected one arm64 NetGo library in {package}')
        library = Path(tmp)/'libnetgo_sdk.so'
        library.write_bytes(archive.read(name))
        symbols = subprocess.check_output(
            [nm, '-D', '--defined-only', '--just-symbol-name', library], env=ENV, text=True)
        found = {symbol for symbol in symbols.splitlines() if symbol.startswith(('Java_', 'ng_'))}
        expected = android_exports(flavor)
        if not expected or found != expected:
            raise ValueError(f'{flavor} APK native export mismatch: {sorted(found ^ expected)}')


def build_android(args):
    sdk=Path(os.environ.get('ANDROID_HOME') or os.environ.get('ANDROID_SDK_ROOT') or ROOT/'.tools/android')
    ndk=Path(os.environ.get('ANDROID_NDK_ROOT') or sdk/'ndk/30.0.16248370')
    host='windows-x86_64' if os.name=='nt' else 'darwin-x86_64' if platform.system()=='Darwin' else 'linux-x86_64'
    tool=ndk/'toolchains/llvm/prebuilt'/host/'bin';compiler=tool/('aarch64-linux-android31-clang.cmd' if os.name=='nt' else 'aarch64-linux-android31-clang')
    if not compiler.is_file(): raise ValueError(f'Android NDK 30 is required: {compiler}')
    extra={'CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER':str(compiler),'CC_aarch64_linux_android':str(compiler),'AR_aarch64_linux_android':str(tool/'llvm-ar'),'ANDROID_NDK_HOME':str(ndk)}
    flavors = ('full', 'remote')
    for flavor in flavors:
        binary = cargo('netgo-sdk', 'aarch64-linux-android', extra, default_features=flavor == 'full')
        copy(binary/'libnetgo_sdk.so', CACHE/'android-jni'/flavor/'arm64-v8a/libnetgo_sdk.so')
    command=ROOT/'apps/android'/('gradlew.bat' if os.name=='nt' else 'gradlew')
    run([command,'--no-daemon','--console=plain',f'-PnetgoVersion={args.version}',f'-PnetgoVersionCode={args.version_code}','assembleFullRelease','assembleRemoteRelease'],cwd=ROOT/'apps/android')
    with distribution(args, ROOT/'dist/android-client') as folder:
        for flavor in flavors:
            release = ROOT/'apps/android/app/build/outputs/apk'/flavor/'release'
            packages = list(release.glob('*.apk'))
            if len(packages) != 1:
                raise ValueError(f'Expected one {flavor} release APK in {release}')
            check_android_apk(packages[0], flavor, tool/('llvm-nm.exe' if os.name == 'nt' else 'llvm-nm'))
            copy(packages[0], folder/packages[0].name)

def build_ios(args):
    from apple_project import check_ios_dependencies, create
    with distribution(args, ROOT/'dist/ios-client') as folder:
        for kind in (['iphoneos','iphonesimulator'] if args.sdk=='both' else [args.sdk]):
            target='aarch64-apple-ios' if kind=='iphoneos' else 'aarch64-apple-ios-sim'
            sysroot=subprocess.check_output(['xcrun','--sdk',kind,'--show-sdk-path'],text=True).strip()
            binary=cargo('netgo-sdk',target,{'SDKROOT':sysroot,'IPHONEOS_DEPLOYMENT_TARGET':'17.0'})
            project=create(CACHE/f'ios-project-{kind}',binary/'libnetgo_sdk.a',selected_version=args.version,build_number=args.build_number)
            derived=CACHE/f'ios-derived-{kind}'
            run(['xcodebuild', '-project', project, '-scheme', 'NetGo', '-configuration', 'Release',
                 '-sdk', kind, '-derivedDataPath', derived, 'CODE_SIGNING_ALLOWED=NO',
                 'ARCHS=arm64', 'ONLY_ACTIVE_ARCH=YES', 'build'])
            app=next((derived/'Build/Products').glob('Release-*/NetGo.app'))
            for executable in (app/'NetGo', app/'PlugIns/NetGoTunnel.appex/NetGoTunnel'):
                report = subprocess.check_output(['xcrun', 'otool', '-L', executable], env=ENV, text=True)
                check_ios_dependencies(report)
            zip_folder(app,folder/f'NetGo-{args.version}-{kind}-{args.arch}.zip',root_name=app.name)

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
    if args.remote_only and args.target not in ('windows', 'linux-client', 'macos'):
        parser.error('--remote-only applies only to desktop packages')
    if args.target != 'ios' and args.sdk != 'both':
        parser.error('--sdk applies only to iOS packages')
    try:
        vars(args).update(config(args.target, args.version, args.arch))
    except ValueError as error:
        parser.error(str(error))
    if args.plan: print(json.dumps(vars(args),indent=2));return
    ENV['NETGO_BUILD_VERSION'] = args.version
    (ROOT/'dist').mkdir(exist_ok=True)
    {'windows':build_windows,'linux-client':build_linux,'linux-server':build_server,'vps':build_server,'macos':build_macos,'android':build_android,'ios':build_ios}[args.target](args)
if __name__=='__main__': main()
