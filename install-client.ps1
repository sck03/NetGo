[CmdletBinding()]
param([Parameter(Mandatory)][string]$Source,[string]$Destination=(Join-Path $env:LOCALAPPDATA 'NetGo'))
$ErrorActionPreference='Stop'
$taskSource=(Resolve-Path -LiteralPath $Source).Path
foreach($taskName in @('NetGo.exe','netgo-agent.exe','netgo_media.dll','wintun.dll')){
    if(-not(Test-Path -LiteralPath (Join-Path $taskSource $taskName) -PathType Leaf)){throw "Missing package file: $taskName"}
}
New-Item -ItemType Directory -Force -Path $Destination | Out-Null
foreach($taskName in @('NetGo.exe','netgo-agent.exe','netgo_media.dll','wintun.dll','THIRD_PARTY_NOTICES.md','WINTUN-LICENSE.txt')){
    $taskPath=Join-Path $taskSource $taskName
    if(Test-Path -LiteralPath $taskPath){Copy-Item -LiteralPath $taskPath -Destination (Join-Path $Destination $taskName) -Force}
}
Write-Output (Join-Path $Destination 'NetGo.exe')
