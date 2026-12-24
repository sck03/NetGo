#!/usr/bin/env python3
"""Build only the native macOS client and its required network components."""
import argparse
import importlib.util
import os
import json
from pathlib import Path
import platform
import shutil
import subprocess
import hashlib
import zipfile
from apple_toolchain import ROOT, environment, native, run, sums, licenses
from apple_project import create
from build_config import config, netbird_ldflags, project_ldflags, write_buildinfo

def package_remote(build_config,args,archive,env):
    project=create('macOS',ROOT/'.cache/project-macos-remote',archive,selected_version=build_config['version'],build_number=args.build_number,remote_only=True)
    build=ROOT/'.cache/xcode-macos-remote'
    run(['xcodebuild','-project',project,'-target','NetGoRemote','-configuration','Release','-sdk','macosx',
         'ARCHS='+args.arch,'SYMROOT='+str(build),'CODE_SIGNING_ALLOWED=NO','build'],env=env)
    output=ROOT/('dist/remote-macos-'+args.arch);output.mkdir(parents=True,exist_ok=True)
    app=output/'NetGoRemote.app'
    if app.exists():raise ValueError('Retain the previous remote App before packaging again')
    shutil.copytree(build/'Release/NetGoRemote.app',app)
    resources=app/'Contents/Resources';resources.mkdir(parents=True,exist_ok=True)
    for source,name in [(ROOT/'docs/DIRECT.zh-CN.md','README.md'),(ROOT/'THIRD_PARTY_NOTICES.md','THIRD_PARTY_NOTICES.md'),
                        (ROOT/'.cache/openssl-apple-source/LICENSE.txt','OpenSSL-LICENSE.txt')]:shutil.copy2(source,resources/name)
    if any(p.name in ('netbird','netgo-client-service','install-network.sh') for p in app.rglob('*')):
        raise ValueError('Remote App contains a VPN engine or maintenance component')
    run(['codesign','--force','--sign','-',app],env=env)
    destination=output/('NetGoRemote-'+build_config['version']+'-macos-'+args.arch+'.zip')
    files=sorted(p for p in app.rglob('*') if p.is_file())
    with zipfile.ZipFile(destination,'w',zipfile.ZIP_DEFLATED,compresslevel=9) as archive:
        for path in files:archive.write(path,path.relative_to(output).as_posix())
        archive.writestr('SHA256SUMS',''.join(hashlib.sha256(p.read_bytes()).hexdigest()+'  '+p.relative_to(output).as_posix()+'\n' for p in files))
    write_buildinfo(output,'macos',build_config['version'],args.arch,product='remote',build_number=args.build_number)
    sums(output);run([app/'Contents/MacOS/NetGoRemote','--smoke'],env=env)

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--arch',choices=('arm64','x86_64'),default='arm64' if platform.machine()=='arm64' else 'x86_64')
    parser.add_argument('--version')
    parser.add_argument('--build-number',type=int,default=1)
    parser.add_argument('--remote-only',action='store_true')
    parser.add_argument('--plan',action='store_true');args=parser.parse_args()
    build_config=config('macos',args.version,args.arch)
    if args.build_number<1:parser.error('build number must be positive')
    if args.plan:print(json.dumps(dict(build_config,build_number=args.build_number,remote_only=args.remote_only)));print('macOS: independent remote App only; no Go service or VPN engine.' if args.remote_only else 'macOS: full client and independent remote App; macOS 14+; stable Xcode required.');return
    env=environment()
    # Check Swift and the shared C headers before the expensive native/Go build.
    swift_sources=sorted((ROOT/'apps/apple/Shared').glob('*.swift'))+sorted((ROOT/'apps/apple/macOS').glob('*.swift'))
    check=['xcrun','swiftc','-swift-version','5','-typecheck','-parse-as-library',
         '-target',args.arch+'-apple-macosx14.0','-module-cache-path',ROOT/'.cache/apple-tests/modules',
         '-I',ROOT/'apps/apple/Bridge','-Xcc','-I'+str(ROOT/'packages/remote-client/include'),
         '-Xcc','-I'+str(ROOT/'packages/remote-core/include')]
    if not args.remote_only:run([*check,*swift_sources],env=env)
    run([*check,'-D','NETGO_REMOTE_ONLY',*swift_sources],env=env)
    if args.remote_only:
        package_remote(build_config,args,native('macosx',args.arch,'14.0',env),env);return
    run(['go','test','./internal/ipc'],env=env)
    tests=ROOT/'.cache/apple-tests';tests.mkdir(parents=True,exist_ok=True)
    run(['xcrun','swiftc','-swift-version','5','-parse-as-library',ROOT/'apps/apple/Shared/ControlResponse.swift',ROOT/'apps/apple/tests/ControlResponseTests.swift','-o',tests/'control-response'],env=env)
    run([tests/'control-response'],env=env)
    run(['xcrun','swiftc','-swift-version','5','-parse-as-library',ROOT/'apps/apple/Shared/DesktopConnectionCoordinator.swift',ROOT/'apps/apple/tests/ConnectionCoordinatorTests.swift','-o',tests/'connections'],env=env)
    run([tests/'connections'],env=env)
    run(['xcrun','swiftc','-swift-version','5','-parse-as-library',ROOT/'apps/apple/Shared/RemoteHostPage.swift',ROOT/'apps/apple/tests/RemoteHostPageTests.swift','-o',tests/'remote-host-page'],env=env)
    run([tests/'remote-host-page',ROOT/'tests/contracts/remote-inventory.json',ROOT/'tests/contracts/remote-status.json'],env=env)
    archive=native('macosx',args.arch,'14.0',env)
    target='arm64' if args.arch=='arm64' else 'amd64'
    env.update(GOOS='darwin',GOARCH=target,CGO_ENABLED='1',CC='clang -arch '+args.arch)
    binaries=ROOT/'.cache/macos-binaries';binaries.mkdir(exist_ok=True)
    run(['go','build','-trimpath','-ldflags='+project_ldflags(build_config['version']),'-o',binaries/'netgo-client-service','./cmd/netgo-client-service'],env=env)
    upstream=Path(subprocess.check_output(['python3','-B',str(ROOT/'scripts/prepare-upstream.py'),'--path-only'],env=env,text=True).strip())
    run(['go','build','-trimpath','-ldflags='+netbird_ldflags(),'-o',binaries/'netbird','./client'],cwd=upstream,env=env)
    resources=licenses(ROOT/'.cache/macos-legal/licenses',upstream,env)
    project=create('macOS',ROOT/'.cache/project-macos',archive,resources=resources,selected_version=build_config['version'],build_number=args.build_number)
    build=ROOT/'.cache/xcode-macos'
    run(['xcodebuild','-project',project,'-target','NetGo','-configuration','Release','-sdk','macosx','ARCHS='+args.arch,'SYMROOT='+str(build),'CODE_SIGNING_ALLOWED=NO','build'],env=env)
    output=ROOT/'dist/macos-client';output.mkdir(parents=True,exist_ok=True)
    app=output/'NetGo.app'
    if app.exists():raise ValueError('Retain or move the previous App before a fresh packaging run')
    shutil.copytree(build/'Release/NetGo.app',app)
    resources=app/'Contents/Resources';(resources/'bin').mkdir(parents=True);(resources/'maintenance').mkdir()
    for name in ('netbird','netgo-client-service'):shutil.copy2(binaries/name,resources/'bin'/name)
    sums(resources/'bin')
    shutil.copy2(ROOT/'apps/apple/macOS/install-network.sh',resources/'maintenance/install-network.sh')
    for name in ('netbird','netgo-client-service'):run(['codesign','--force','--sign','-',resources/'bin'/name],env=env)
    sums(resources/'bin');run(['codesign','--force','--sign','-',app],env=env)
    destination=output/('NetGo-'+build_config['version']+'-macos-'+args.arch+'.zip')
    run(['ditto','-c','-k','--sequesterRsrc','--keepParent',app,destination],env=env)
    write_buildinfo(output,'macos',build_config['version'],args.arch,build_number=args.build_number)
    sums(output);run([app/'Contents/MacOS/NetGo','--smoke'],env=env)
    package_remote(build_config,args,archive,env)

if __name__=='__main__':main()
