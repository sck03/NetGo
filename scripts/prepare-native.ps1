param([string]$Toolchain='D:\msys64\ucrt64',[switch]$SkipOpenSSLBuild,[switch]$RemoteOnly)
$ErrorActionPreference='Stop'
$root=Split-Path -Parent $PSScriptRoot
$lock=Get-Content -LiteralPath (Join-Path $root 'upstream/versions.lock.json') -Raw | ConvertFrom-Json
$json=Join-Path $root '.tools\native-json\nlohmann\json.hpp'
New-Item -ItemType Directory -Path (Split-Path -Parent $json) -Force|Out-Null
if(-not(Test-Path -LiteralPath $json)){Invoke-WebRequest $lock.json.url -OutFile $json}
if((Get-FileHash -LiteralPath $json -Algorithm SHA256).Hash.ToLower() -ne $lock.json.sha256){throw 'JSON source checksum mismatch'}
if(-not $RemoteOnly){
 $wintun=Join-Path $root ".tools\wintun-$($lock.wintun.version).zip"
 if(-not(Test-Path -LiteralPath $wintun)){Invoke-WebRequest $lock.wintun.url -OutFile $wintun}
 if((Get-FileHash -LiteralPath $wintun -Algorithm SHA256).Hash.ToLower() -ne $lock.wintun.sha256){throw 'Wintun archive checksum mismatch'}
 $driver=Join-Path $root '.tools\wintun-package\wintun\bin\amd64\wintun.dll'
 if(-not(Test-Path -LiteralPath $driver)){Expand-Archive -LiteralPath $wintun -DestinationPath (Join-Path $root '.tools\wintun-package')}
 if((Get-AuthenticodeSignature -LiteralPath $driver).Status -ne 'Valid'){throw 'Wintun signature invalid'}
}
$sslSource=Join-Path $root '.tools\openssl-source'
$sslRoot=Join-Path $root '.tools\openssl-native'
$commit=$lock.openssl.commit
$revisionFile=Join-Path $sslRoot 'netgo-revision.txt'
$ready=(Test-Path -LiteralPath $revisionFile -PathType Leaf) -and
       ((Get-Content -LiteralPath $revisionFile -Raw).Trim() -eq $commit) -and
       (Test-Path -LiteralPath (Join-Path $sslRoot 'include\openssl\ssl.h') -PathType Leaf) -and
       (Test-Path -LiteralPath (Join-Path $sslRoot 'lib64\libssl.a') -PathType Leaf) -and
       (Test-Path -LiteralPath (Join-Path $sslRoot 'lib64\libcrypto.a') -PathType Leaf)
$license=Join-Path $sslRoot 'LICENSE.txt'
if(-not $ready -and $SkipOpenSSLBuild){throw "OpenSSL $($lock.openssl.version) static libraries unavailable or stale"}
# Keep the license with the installed libraries so packaging survives source cleanup.
if(-not $ready -or -not(Test-Path -LiteralPath $license -PathType Leaf)){
 # Cleanup may leave an empty directory tree. Initialize it without deleting it,
 # and require its own .git so revision checks never walk into the parent project.
 if(-not(Test-Path -LiteralPath (Join-Path $sslSource '.git\HEAD') -PathType Leaf)){
  if(Test-Path -LiteralPath $sslSource){
   if((Get-Item -LiteralPath $sslSource).Attributes -band [IO.FileAttributes]::ReparsePoint){throw 'Linked OpenSSL source directory'}
   foreach($item in Get-ChildItem -LiteralPath $sslSource -Force -Recurse){
    if(-not $item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)){throw 'OpenSSL source contains unverified files or links'}
   }
  }
  git init --quiet $sslSource;if($LASTEXITCODE -ne 0){throw 'OpenSSL repository initialization failed'}
  git -C $sslSource remote add origin https://github.com/openssl/openssl.git;if($LASTEXITCODE -ne 0){throw 'OpenSSL remote setup failed'}
  git -C $sslSource fetch --depth 1 origin $commit;if($LASTEXITCODE -ne 0){throw 'OpenSSL fetch failed'}
  git -C $sslSource checkout --detach FETCH_HEAD;if($LASTEXITCODE -ne 0){throw 'OpenSSL checkout failed'}
 }
 if((git -C $sslSource rev-parse HEAD) -ne $commit){throw 'OpenSSL source revision mismatch'}
 if(-not $ready){
  function Posix([string]$p){$p=[IO.Path]::GetFullPath($p).Replace('\','/');return '/'+$p.Substring(0,1).ToLower()+$p.Substring(2)}
  $bash=Join-Path (Split-Path -Parent $Toolchain) 'usr\bin\bash.exe'
  if(-not(Test-Path -LiteralPath $bash)){throw 'MSYS2 bash/perl/make and UCRT64 GCC are required'}
  $command='export PATH="$2/bin:$2/../usr/bin:$PATH"; cd "$1"; "$2/../usr/bin/perl.exe" Configure mingw64 no-shared no-tests no-module no-asm no-legacy --prefix="$3" && "$2/../usr/bin/make.exe" -j8 && "$2/../usr/bin/make.exe" install_sw'
  & $bash '--noprofile' '--norc' '-c' $command '--' (Posix $sslSource) (Posix $Toolchain) $sslRoot.Replace('\','/')
  if($LASTEXITCODE -ne 0){throw 'OpenSSL static build failed'}
  Set-Content -LiteralPath $revisionFile -Value $commit -Encoding ascii
 }
 Copy-Item -LiteralPath (Join-Path $sslSource 'LICENSE.txt') -Destination $license -Force
}
Write-Host "Native inputs verified: OpenSSL $($lock.openssl.version), JSON $($lock.json.version)."
if(-not $RemoteOnly){Write-Host "VPN input verified: signed Wintun $($lock.wintun.version)."}
