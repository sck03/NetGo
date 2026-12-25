import importlib.util
import hashlib
import json
import os
import re
from pathlib import Path
import sys
import tarfile
import tempfile
import unittest
import zipfile
from contextlib import contextmanager
from unittest import mock

SCRIPTS=Path(__file__).resolve().parents[2]/'scripts'
sys.path.insert(0,str(SCRIPTS))
from build_config import config,version,model_contract
from ci_metadata import resolve

def module(name,file):
    spec=importlib.util.spec_from_file_location(name,SCRIPTS/file)
    item=importlib.util.module_from_spec(spec);spec.loader.exec_module(item);return item
stage=module('stage_release','stage-release.py')
publisher=module('publish_release','publish-release.py')
SHA='a'*40

@contextmanager
def environment(values=None):
    # Preserve unrelated process variables, including empty Git config values
    # that Windows removes if the whole environment is cleared and restored.
    keys=('GITHUB_SHA','GITHUB_EVENT_NAME','NETGO_PUBLISH','NETGO_VERSION','NETGO_ARCH','NETGO_REQUESTED_VERSION','NETGO_REQUESTED_ARCH')
    saved={key:os.environ.get(key) for key in keys}
    try:
        for key in keys:os.environ.pop(key,None)
        os.environ.update(values or {})
        yield
    finally:
        for key,value in saved.items():
            if value is None:os.environ.pop(key,None)
            else:os.environ[key]=value

class FakeAPI:
    def __init__(self,race=False):self.release=None;self.tag=SHA;self.assets=[];self.writes=[];self.race=race
    def maybe(self,path):
        if path.startswith('/releases/tags/'):return self.release if self.release and not self.release['draft'] else None
        if path.startswith('/git/ref/tags/'):return {'object':{'sha':self.tag}} if self.tag else None
        if path.startswith('/commits/'):return {'sha':SHA}
        raise AssertionError(path)
    def request(self,path,method='GET',data=None,upload=False):
        if method=='GET' and path.startswith('/commits/'):return {'sha':self.tag}
        if method=='GET' and path.startswith('/releases?'):return [self.release] if self.release else []
        if path=='/releases' and method=='POST':
            self.writes.append(path);self.tag=self.tag or SHA;self.release={'id':1,'draft':data['draft'],'prerelease':data['prerelease'],'target_commitish':SHA,'tag_name':data['tag_name'],'html_url':'https://github.com/example/repo/releases/tag/'+data['tag_name']}
            if self.race:self.race=False;raise publisher.APIError(422)
            return self.release
        if method=='GET' and path.startswith('/releases/1/assets'):return self.assets
        if upload:
            import hashlib,urllib.parse
            name=urllib.parse.parse_qs(urllib.parse.urlsplit(path).query)['name'][0]
            self.writes.append(name);item={'id':len(self.assets)+10,'name':name,'size':len(data),'digest':'sha256:'+hashlib.sha256(data).hexdigest()};self.assets.append(item);return item
        raise AssertionError((path,method))

class ReleaseTests(unittest.TestCase):
    def test_android_editions_and_release_assets(self):
        android = module('android_client', 'build-android-client.py')
        data = dict(target='android', version='0.3.1', arch='arm64', sdk='android')
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            output = root / 'dist/android-client'
            output.mkdir(parents=True)
            (output / 'BUILDINFO.json').write_text(json.dumps(data))
            for edition, product in [('full', 'NetGo'), ('remote', 'NetGoRemote')]:
                full = edition == 'full'
                manifest = 'org.netgo.client NetGoVpnService android.permission.BIND_VPN_SERVICE' if full else 'org.netgo.remote'
                for kind in ['debug', 'unsigned']:
                    path = output / f'{product}-0.3.1-android-arm64-{kind}.apk'
                    with zipfile.ZipFile(path, 'w') as archive:
                        archive.writestr('AndroidManifest.xml', manifest.encode('utf-16-le'))
                        archive.writestr('lib/arm64-v8a/libnetgo-remote-jni.so', b'viewer')
                        if full:
                            archive.writestr('lib/arm64-v8a/libgojni.so', b'vpn')
                    android.verify_apk(path, edition)
            self.assertEqual(len(stage.assets(data, root)), 5)
            with zipfile.ZipFile(path, 'a') as archive:
                archive.writestr('lib/arm64-v8a/libgojni.so', b'vpn')
            with self.assertRaisesRegex(ValueError, 'VPN library'):
                android.verify_apk(path, 'remote')

    def test_locked_inputs_match_builds(self):
        root = SCRIPTS.parent
        def load(path):
            return json.loads((root / path).read_text(encoding='utf-8'))

        lock = load('upstream/versions.lock.json')
        releases = load('upstream/releases.json')['releases']
        package = load('package.json')
        npm = load('package-lock.json')['packages']
        for field in ('dependencies', 'devDependencies', 'engines'):
            self.assertEqual(npm[''][field], package[field], field)
        self.assertEqual(lock['frontend'], {**package['dependencies'], **package['devDependencies']})
        for name, pinned in lock['frontend'].items():
            self.assertEqual(releases[name]['version'], pinned, name)
            self.assertEqual(npm['node_modules/' + name]['version'], pinned, name)
        self.assertIn(releases['typescript']['exception'], lock['exceptions'])

        tools = lock['toolchain']
        self.assertEqual(package['engines']['node'], '>=' + tools['node'])
        self.assertEqual(releases['node']['version'], 'v' + tools['node'])
        self.assertEqual(releases['go']['version'], 'go' + tools['go'])
        netbird = 'v' + lock['netbird']['version']
        self.assertEqual(releases['netbird']['version'], netbird)
        mod = (root / 'go.mod').read_text(encoding='utf-8').splitlines()
        self.assertIn('toolchain go' + tools['go'], mod)
        self.assertIn('github.com/netbirdio/netbird ' + netbird, [line.strip() for line in mod])
        for arch, inputs in lock['linux_toolchain_archives'].items():
            node_arch = 'x64' if arch == 'amd64' else arch
            name = f"node-v{tools['node']}-linux-{node_arch}.tar.xz"
            self.assertEqual(inputs['node']['filename'], name)
            self.assertEqual(inputs['node']['url'], f"https://nodejs.org/dist/v{tools['node']}/{name}")
        for workflow in (root / '.github/workflows').glob('*.yml'):
            text = workflow.read_text(encoding='utf-8')
            for tool, value in re.findall(r'''\b(node|go)-version:\s*['"]?([\d.]+)''', text):
                self.assertEqual(value, tools[tool], workflow.name)

    def test_model_contract_uses_source_versions_and_rejects_missing_constants(self):
        with tempfile.TemporaryDirectory() as temporary:
            root=Path(temporary);source=root/'internal/model/model.go';source.parent.mkdir(parents=True)
            source.write_text('package model\nconst Protocol = 2\nconst Schema = 17\n',encoding='utf-8')
            self.assertEqual(model_contract(root),{'protocol':2,'schema':17})
            source.write_text('package model\nconst Protocol = 2\n',encoding='utf-8')
            with self.assertRaises(ValueError):model_contract(root)

    def data(self):return resolve('linux-client',{'NETGO_REQUESTED_VERSION':'0.3.1','NETGO_REQUESTED_ARCH':'amd64'})
    def payload(self,root):
        data=self.data();folder=root/'dist/linux-desktop-amd64';folder.mkdir(parents=True)
        (folder/'BUILDINFO.json').write_text(json.dumps({'version':'0.3.1','arch':'amd64'}))
        sample=root/'program';sample.write_bytes(b'program')
        archive=root/'dist/NetGo-0.3.1-linux-client-amd64.tar.gz'
        with tarfile.open(archive,'w:gz') as tar:tar.add(sample,arcname='linux-desktop-amd64/netgo-desktop')
        remote=root/'dist/remote-linux-amd64';remote.mkdir()
        files=('netgo-remote','netgo-remote.desktop','THIRD_PARTY_NOTICES.md','README.md')
        for name in files:(remote/name).write_bytes(b'remote program' if name=='netgo-remote' else b'notice')
        (remote/'SHA256SUMS').write_text(''.join(hashlib.sha256((remote/name).read_bytes()).hexdigest()+'  '+name+'\n' for name in files))
        with tarfile.open(root/'dist/NetGo-0.3.1-remote-linux-amd64.tar.gz','w:gz') as tar:
            for name in (*files,'SHA256SUMS'):tar.add(remote/name,arcname='remote-linux-amd64/'+name)
        output=root/'release';stage.stage(data,output,root,commit=SHA);return output
    def test_versions_and_real_architectures(self):
        self.assertEqual(version('0.3.1-rc.2+build.7'),'0.3.1-rc.2+build.7')
        for value in ('v0.3.1','01.2.3','0.3.1-01','0.3.1-rc..1','0.3.1+..','0.3.1; echo token','0.3.1\n','65536.0.0'):
            with self.subTest(value=value),self.assertRaises(ValueError):version(value)
        self.assertEqual(config('linux-server','0.3.1','arm64')['arch'],'arm64')
        self.assertEqual(config('vps','0.3.1','arm64')['arch'],'arm64')
        with self.assertRaises(ValueError):config('linux-server','0.3.1','arm')
        self.assertEqual(config('macos','0.3.1','x86_64')['arch'],'x86_64')
    def test_windows_stages_independent_remote_without_vpn_or_stale_files(self):
        pack = module('package_windows_client', 'package-windows-client.py')
        data = resolve('windows', {'NETGO_REQUESTED_VERSION': '0.3.1'})
        with tempfile.TemporaryDirectory() as temporary, environment():
            root = Path(temporary)
            windows = root / 'dist/windows-client'
            remote = root / 'dist/remote-windows-amd64'
            for folder in (windows, remote, root/'.cache', root/'docs', root/'.tools/openssl-source'):
                folder.mkdir(parents=True)
            (windows/'BUILDINFO.json').write_text(json.dumps({'version':'0.3.1'}))
            (windows/'NetGo-0.3.1-windows-amd64-Setup.exe').write_bytes(b'setup')
            with zipfile.ZipFile(windows/'NetGo-0.3.1-windows-amd64-portable.zip', 'w') as z:
                z.writestr('NetGo.exe', b'site')
            for path in ('THIRD_PARTY_NOTICES.md', 'docs/DIRECT.zh-CN.md', '.tools/openssl-source/LICENSE.txt'):
                (root/path).write_bytes(b'notice')
            exe = remote / 'NetGoRemote.exe'
            exe.write_bytes(b'direct')
            (remote/'wintun.dll').write_bytes(b'stale')
            meta = dict(product='remote', platform='windows', version='0.3.1', arch='amd64')
            with mock.patch.object(pack, 'ROOT', root), mock.patch.object(pack.subprocess, 'check_output', return_value=json.dumps(meta)):
                self.assertEqual(pack.openssl_license(), root/'.tools/openssl-source/LICENSE.txt')
                (root/'.tools/openssl-source').rename(root/'.tools/openssl-native')
                pack.package_remote('0.3.1', 'amd64')
                with self.assertRaises(ValueError): pack.package_remote('0.3.2', 'amd64')
            name = 'NetGoRemote-0.3.1-windows-amd64.zip'
            manifest = stage.stage(data, root/'release', root, commit=SHA)
            assets = {entry['name'] for entry in manifest['assets']}
            self.assertTrue({name, name+'.sha256'} <= assets)
            self.assertNotIn('NetGoRemote.exe', assets)
            with zipfile.ZipFile(remote/name) as z:
                self.assertEqual(z.read('OpenSSL-LICENSE.txt'), b'notice')
                self.assertEqual(set(z.namelist()), {'NetGoRemote.exe', 'README.md', 'OpenSSL-LICENSE.txt', 'THIRD_PARTY_NOTICES.md', 'SHA256SUMS'})
            exe.write_bytes(b'changed')
            with self.assertRaisesRegex(ValueError, 'differs'): stage.assets(data, root)
            with zipfile.ZipFile(remote/name, 'a') as z: z.writestr('wintun.dll', b'vpn')
            with self.assertRaisesRegex(ValueError, '清单'): stage.assets(data, root)

    def test_first_release_uses_missing_git_ref_instead_of_unknown_commit(self):
        with tempfile.TemporaryDirectory() as temporary,environment():
            output=self.payload(Path(temporary));api=FakeAPI();api.tag=None
            release=publisher.publish(api,output,'stable')
            self.assertEqual(release['tag_name'],'v0.3.1')
            self.assertIn('/releases',api.writes)
    def test_macos_stages_remote_app_and_rejects_vpn_or_changed_build(self):
        data=resolve('macos',{'NETGO_REQUESTED_VERSION':'0.3.1','NETGO_REQUESTED_ARCH':'arm64'})
        with tempfile.TemporaryDirectory() as temporary,environment():
            root=Path(temporary);full=root/'dist/macos-client';full.mkdir(parents=True)
            (full/'BUILDINFO.json').write_text(json.dumps({'version':'0.3.1'}))
            with zipfile.ZipFile(full/'NetGo-0.3.1-macos-arm64.zip','w') as archive:
                archive.writestr('NetGo.app/Contents/MacOS/NetGo',b'full')
            remote=root/'dist/remote-macos-arm64';executable=remote/'NetGoRemote.app/Contents/MacOS/NetGoRemote'
            executable.parent.mkdir(parents=True);executable.write_bytes(b'remote')
            (remote/'BUILDINFO.json').write_text(json.dumps({'version':'0.3.1','product':'remote'}))
            package=remote/'NetGoRemote-0.3.1-macos-arm64.zip'
            name='NetGoRemote.app/Contents/MacOS/NetGoRemote'
            with zipfile.ZipFile(package,'w') as archive:
                archive.writestr(name,b'remote');archive.writestr('SHA256SUMS',hashlib.sha256(b'remote').hexdigest()+'  '+name+'\n')
            manifest=stage.stage(data,root/'release',root,commit=SHA)
            self.assertIn(package.name,{entry['name'] for entry in manifest['assets']})
            executable.write_bytes(b'changed')
            with self.assertRaisesRegex(ValueError,'differs'):stage.assets(data,root)
            executable.write_bytes(b'remote')
            with zipfile.ZipFile(package,'a') as archive:archive.writestr('NetGoRemote.app/Contents/Resources/bin/netbird',b'vpn')
            with self.assertRaisesRegex(ValueError,'VPN'):stage.assets(data,root)
            package.unlink()
            with self.assertRaisesRegex(ValueError,'缺少已构建'):stage.assets(data,root)
    def test_push_cannot_publish_and_stable_rejects_dev_suffix(self):
        with self.assertRaises(ValueError):resolve('vps',{'NETGO_PUBLISH':'true','GITHUB_EVENT_NAME':'push'})
        with self.assertRaises(ValueError):resolve('vps',{'NETGO_REQUESTED_VERSION':'0.3.1-dev','NETGO_PUBLISH':'true','GITHUB_EVENT_NAME':'workflow_dispatch','NETGO_RELEASE_TYPE':'stable'})
        self.assertEqual(resolve('vps',{'GITHUB_EVENT_NAME':'push'})['publish'],'false')
    def test_only_selected_platform_assets_and_sidecars_are_staged(self):
        with tempfile.TemporaryDirectory() as temporary,environment():
            root=Path(temporary);output=self.payload(root);data=publisher.load_payload(output)
            self.assertEqual(len(data['assets']),6)
            self.assertFalse(any(x['name']=='SHA256SUMS' for x in data['assets']))
            self.assertTrue(any(x['name'].endswith('.tar.gz.sha256') for x in data['assets']))
            self.assertTrue(any(x['name']=='NetGo-0.3.1-remote-linux-amd64.tar.gz' for x in data['assets']))
    def test_linux_remote_missing_or_changed_build_is_rejected(self):
        with tempfile.TemporaryDirectory() as temporary,environment():
            root=Path(temporary);self.payload(root)
            executable=root/'dist/remote-linux-amd64/netgo-remote'
            executable.write_bytes(b'changed build')
            with self.assertRaisesRegex(ValueError,'构建程序'):stage.assets(self.data(),root)
            (root/'dist/NetGo-0.3.1-remote-linux-amd64.tar.gz').unlink()
            with self.assertRaisesRegex(ValueError,'缺少已构建'):stage.assets(self.data(),root)
    def test_tampering_is_rejected_before_github_write(self):
        with tempfile.TemporaryDirectory() as temporary,environment():
            output=self.payload(Path(temporary));next(output.glob('*.tar.gz')).write_bytes(b'changed');api=FakeAPI()
            with self.assertRaises(ValueError):publisher.publish(api,output,'stable')
            self.assertEqual(api.writes,[])
    def test_parallel_release_creation_and_identical_retry(self):
        with tempfile.TemporaryDirectory() as temporary,environment():
            output=self.payload(Path(temporary));api=FakeAPI(race=True)
            publisher.publish(api,output,'stable');count=len(api.writes)
            publisher.publish(api,output,'stable');self.assertEqual(len(api.writes),count)
    def test_wrong_commit_and_existing_changed_asset_are_preserved(self):
        with tempfile.TemporaryDirectory() as temporary,environment():
            output=self.payload(Path(temporary));api=FakeAPI();api.tag='b'*40
            with self.assertRaises(ValueError):publisher.publish(api,output,'stable')
            self.assertEqual(api.writes,[])
            api.tag=SHA;publisher.publish(api,output,'stable');api.assets[0]['digest']='sha256:'+'0'*64;count=len(api.writes)
            with self.assertRaises(ValueError):publisher.publish(api,output,'stable')
            self.assertEqual(len(api.writes),count)
    def test_draft_creation_race_and_repeat_reuse_unpublished_release(self):
        with tempfile.TemporaryDirectory() as temporary,environment():
            output=self.payload(Path(temporary));api=FakeAPI(race=True)
            publisher.publish(api,output,'draft');count=len(api.writes)
            self.assertIsNone(api.maybe('/releases/tags/v0.3.1'))
            publisher.publish(api,output,'draft')
            self.assertEqual(len(api.writes),count)
            self.assertEqual(api.writes.count('/releases'),1)
            with self.assertRaises(ValueError):publisher.publish(api,output,'stable')
            self.assertTrue(api.release['draft'])
    def test_draft_lookup_follows_release_pages(self):
        api=FakeAPI();api.release={'tag_name':'v0.3.1','draft':True}
        def page(path,*args,**kwargs):
            return [{'tag_name':'v0.0.'+str(i),'draft':False} for i in range(100)] if path.endswith('page=1') else [api.release]
        with mock.patch.object(api,'request',side_effect=page) as request:
            self.assertEqual(publisher.find_release(api,'v0.3.1'),api.release)
            self.assertEqual(request.call_count,2)
    def test_artifact_download_uses_supported_api_media_type(self):
        api=publisher.GitHub('example/repo','fake-token')
        def response(request,**kwargs):
            if '/actions/artifacts/' in request.full_url and request.get_header('Accept')!='application/vnd.github+json':
                raise publisher.urllib.error.HTTPError(request.full_url,415,'Unsupported Media Type',{},None)
            handle=mock.MagicMock();handle.__enter__.return_value.read.return_value=b'archive';return handle
        with mock.patch.object(api.opener,'open',side_effect=response) as request:
            self.assertEqual(api.binary('/actions/artifacts/123/zip'),b'archive')
            self.assertEqual(api.binary('/releases/assets/456'),b'archive')
            self.assertEqual(request.call_args.args[0].get_header('Accept'),'application/octet-stream')
    def test_no_publish_permission_without_manual_switch(self):
        with environment({'GITHUB_EVENT_NAME':'push','NETGO_PUBLISH':'false'}),mock.patch.object(sys,'argv',['publish-release.py']),mock.patch('sys.stderr'),self.assertRaises(SystemExit):publisher.main()

if __name__=='__main__':unittest.main()
