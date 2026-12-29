# Removes only files owned by the per-user installer. User data is retained.
[CmdletBinding()]
param([string]$Destination=$PSScriptRoot)
$ErrorActionPreference='Stop'
$taskDestination=(Resolve-Path -LiteralPath $Destination).Path
$taskManifest=Join-Path $taskDestination 'install-manifest.json'
$taskInstall=Get-Content -LiteralPath $taskManifest -Raw | ConvertFrom-Json
if($taskInstall.app -cnotin @('NetGo','NetGoRemote')){throw 'Invalid installation manifest'}
$taskApp=$taskInstall.app
$taskAllowed=@("$taskApp.exe",'uninstall-client.ps1','THIRD_PARTY_NOTICES.md','LIBAOM-LICENSE.txt','LIBAOM-PATENTS.txt')
if($taskApp -ceq 'NetGo'){$taskAllowed+=@('netgo-agent.exe','wintun.dll','WINTUN-LICENSE.txt','WINTUN-README.md')}
if(-not $taskInstall.files -or @($taskInstall.files | Where-Object {$_ -cnotin $taskAllowed}).Count){throw 'Invalid installed file list'}
foreach($taskProcess in @(Get-CimInstance Win32_Process | Where-Object {$_.Name -in @("$taskApp.exe",'netgo-agent.exe')})){
    if($taskProcess.ExecutablePath -and (Split-Path -Parent $taskProcess.ExecutablePath) -eq $taskDestination){throw "Exit NetGo and stop its network service before uninstalling (PID $($taskProcess.ProcessId))"}
}
# Only remove a startup entry that points to this exact installation.
$taskRunKey='HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$taskRun=Get-ItemProperty -LiteralPath $taskRunKey -ErrorAction SilentlyContinue
$taskEntry=if($taskRun){$taskRun.PSObject.Properties[$taskApp].Value}
if($taskEntry -and $taskEntry.StartsWith(('"'+(Join-Path $taskDestination "$taskApp.exe")+'"'),[StringComparison]::OrdinalIgnoreCase)){
    Remove-ItemProperty -LiteralPath $taskRunKey -Name $taskApp
}
$taskShortcut=Join-Path ([Environment]::GetFolderPath('Programs')) "$taskApp.lnk"
if($taskInstall.shortcut -eq $taskShortcut -and (Test-Path -LiteralPath $taskShortcut -PathType Leaf)){
    $taskShell=New-Object -ComObject WScript.Shell
    if($taskShell.CreateShortcut($taskShortcut).TargetPath -eq (Join-Path $taskDestination "$taskApp.exe")){
        Remove-Item -LiteralPath $taskShortcut -Force
    }
}
foreach($taskName in @($taskInstall.files)+@('install-manifest.json')){
    $taskPath=Join-Path $taskDestination $taskName
    if(Test-Path -LiteralPath $taskPath -PathType Leaf){Remove-Item -LiteralPath $taskPath -Force}
}
if(-not @(Get-ChildItem -LiteralPath $taskDestination -Force).Count){Remove-Item -LiteralPath $taskDestination}
Write-Output 'Application files removed. Configuration, identity, trusted devices and exchanged files are retained in the user data directory.'
