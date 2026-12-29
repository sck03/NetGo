[CmdletBinding()]
param(
    [string]$Source=$PSScriptRoot,
    [string]$Destination,
    [switch]$RemoteOnly,
    [switch]$NoShortcuts
)
$ErrorActionPreference='Stop'
$taskSource=(Resolve-Path -LiteralPath $Source).Path
if(-not $RemoteOnly -and -not(Test-Path -LiteralPath (Join-Path $taskSource 'NetGo.exe'))){$RemoteOnly=$true}
$taskApp=if($RemoteOnly){'NetGoRemote'}else{'NetGo'}
if(-not $Destination){$Destination=Join-Path $env:LOCALAPPDATA $taskApp}
$taskDestination=[IO.Path]::GetFullPath($Destination)
if($taskDestination -eq $taskSource){throw 'Install into a separate directory from the extracted package'}
$taskNames=@("$taskApp.exe",'uninstall-client.ps1','THIRD_PARTY_NOTICES.md','LIBAOM-LICENSE.txt','LIBAOM-PATENTS.txt')
if(-not $RemoteOnly){$taskNames+=@('netgo-agent.exe','wintun.dll','WINTUN-LICENSE.txt','WINTUN-README.md')}
foreach($taskName in $taskNames){
    if(-not(Test-Path -LiteralPath (Join-Path $taskSource $taskName) -PathType Leaf)){throw "Missing package file: $taskName"}
}
foreach($taskProcess in @(Get-CimInstance Win32_Process | Where-Object {$_.Name -in @("$taskApp.exe",'netgo-agent.exe')})){
    if($taskProcess.ExecutablePath -and (Split-Path -Parent $taskProcess.ExecutablePath) -eq $taskDestination){throw "Exit NetGo and stop its network service before updating (PID $($taskProcess.ProcessId))"}
}
New-Item -ItemType Directory -Force -Path $taskDestination | Out-Null
foreach($taskName in $taskNames){
    Copy-Item -LiteralPath (Join-Path $taskSource $taskName) -Destination (Join-Path $taskDestination $taskName) -Force
}
$taskShortcut=$null
if(-not $NoShortcuts){
    $taskShortcut=Join-Path ([Environment]::GetFolderPath('Programs')) "$taskApp.lnk"
    $taskShell=New-Object -ComObject WScript.Shell
    $taskLink=$taskShell.CreateShortcut($taskShortcut)
    $taskLink.TargetPath=Join-Path $taskDestination "$taskApp.exe"
    $taskLink.WorkingDirectory=$taskDestination
    $taskLink.Description=if($RemoteOnly){'NetGo Remote'}else{'NetGo'}
    $taskLink.Save()
}
[ordered]@{app=$taskApp;files=$taskNames;shortcut=$taskShortcut} | ConvertTo-Json -Depth 3 |
    Set-Content -LiteralPath (Join-Path $taskDestination 'install-manifest.json') -Encoding utf8
Write-Output (Join-Path $taskDestination "$taskApp.exe")
Write-Output 'Installed for the current user. Login startup is managed in the app tray/settings; screen capture still requires user authorization.'
