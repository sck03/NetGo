# Remove owned program files. Preserve configuration, identity and user data.
[CmdletBinding()]
param([string]$Destination = $PSScriptRoot)
$ErrorActionPreference = 'Stop'
$taskDestination = (Resolve-Path -LiteralPath $Destination).Path
$taskManifest = Join-Path $taskDestination 'install-manifest.json'
$taskFolder = Get-Item -LiteralPath $taskDestination -Force
$taskManifestFile = Get-Item -LiteralPath $taskManifest -Force
if (-not $taskFolder.PSIsContainer -or ($taskFolder.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
    $taskManifestFile.PSIsContainer -or ($taskManifestFile.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
    $taskDestination.TrimEnd('\') -eq [IO.Path]::GetPathRoot($taskDestination).TrimEnd('\')) {
    throw 'Invalid installation directory or manifest'
}
$taskInstall = Get-Content -LiteralPath $taskManifest -Raw | ConvertFrom-Json
if ($taskInstall.app -cnotin @('NetGo','NetGoRemote') -or $taskInstall.networkService -isnot [bool]) {
    throw 'Invalid installation manifest'
}
$taskApp = $taskInstall.app
$taskAllowed = @("$taskApp.exe",'uninstall-client.ps1','THIRD_PARTY_NOTICES.md','LIBAOM-LICENSE.txt','LIBAOM-PATENTS.txt')
if ($taskApp -ceq 'NetGo') { $taskAllowed += @('netgo-agent.exe','wintun.dll','WINTUN-LICENSE.txt','WINTUN-README.md') }
if ($taskInstall.networkService) {
    if ($taskApp -cne 'NetGo') { throw 'Invalid service installation' }
    . (Join-Path $PSScriptRoot 'network-service.ps1')
    $taskLayout = Get-NetGoServiceLayout
    if ($taskDestination -ne $taskLayout.Directory) { throw 'Unexpected system service location' }
    $taskAllowed += @('network-service.ps1','network-service.owner')
} elseif (Test-Path -LiteralPath (Join-Path $taskDestination 'network-service.owner')) {
    throw 'The manifest does not match a network service installation'
}
if ($taskInstall.files -isnot [array] -or $taskInstall.files.Count -ne $taskAllowed.Count -or
    @(Compare-Object -ReferenceObject $taskAllowed -DifferenceObject $taskInstall.files -CaseSensitive).Count) {
    throw 'Invalid installed file list'
}
foreach ($taskProcess in @(Get-CimInstance Win32_Process | Where-Object { $_.Name -in @("$taskApp.exe",'netgo-agent.exe') })) {
    if ($taskInstall.networkService -and $taskProcess.Name -eq 'netgo-agent.exe') { continue }
    if ($taskProcess.ExecutablePath -and (Split-Path -Parent $taskProcess.ExecutablePath) -eq $taskDestination) {
        throw "Exit the client and its interactive network agent before uninstalling (PID $($taskProcess.ProcessId))"
    }
}
if ($taskInstall.networkService) { Remove-NetGoNetworkService $taskLayout }

# Only remove a startup entry that points to this exact installation.
$taskRunKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$taskRun = Get-ItemProperty -LiteralPath $taskRunKey -ErrorAction SilentlyContinue
$taskEntry = if ($taskRun) { $taskRun.PSObject.Properties[$taskApp].Value }
if ($taskEntry -and $taskEntry.StartsWith(('"'+(Join-Path $taskDestination "$taskApp.exe")+'"'),[StringComparison]::OrdinalIgnoreCase)) {
    Remove-ItemProperty -LiteralPath $taskRunKey -Name $taskApp
}
$taskShortcut = Join-Path ([Environment]::GetFolderPath('Programs')) "$taskApp.lnk"
if ($taskInstall.shortcut -eq $taskShortcut -and (Test-Path -LiteralPath $taskShortcut -PathType Leaf)) {
    $taskShell = New-Object -ComObject WScript.Shell
    if ($taskShell.CreateShortcut($taskShortcut).TargetPath -eq (Join-Path $taskDestination "$taskApp.exe")) {
        Remove-Item -LiteralPath $taskShortcut -Force
    }
}
foreach ($taskName in $taskAllowed + @('install-manifest.json')) {
    $taskPath = Join-Path $taskDestination $taskName
    if (Test-Path -LiteralPath $taskPath -PathType Leaf) { Remove-Item -LiteralPath $taskPath -Force }
}
if (-not @(Get-ChildItem -LiteralPath $taskDestination -Force).Count) { [IO.Directory]::Delete($taskDestination, $false) }
Write-Output 'Application files removed. Network configuration, identity, trusted devices and exchanged files are retained.'
