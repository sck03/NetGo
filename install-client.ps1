[CmdletBinding()]
param(
    [string]$Source = $PSScriptRoot,
    [string]$Destination,
    [switch]$RemoteOnly,
    [switch]$NoShortcuts,
    [switch]$NetworkService
)
$ErrorActionPreference = 'Stop'
$taskSource = (Resolve-Path -LiteralPath $Source).Path
if (-not (Test-Path -LiteralPath (Join-Path $taskSource 'NetGo.exe'))) { $RemoteOnly = $true }
$taskApp = if ($RemoteOnly) { 'NetGoRemote' } else { 'NetGo' }
if ($NetworkService) {
    if ($RemoteOnly) { throw 'The remote-only client has no network service' }
    if ($Destination) { throw 'The network service requires the fixed Program Files location' }
    . (Join-Path $PSScriptRoot 'network-service.ps1')
    $taskLayout = Get-NetGoServiceLayout
    $Destination = $taskLayout.Directory
} elseif (-not $Destination) {
    $Destination = Join-Path $env:LOCALAPPDATA $taskApp
}
$taskDestination = [IO.Path]::GetFullPath($Destination)
if ($taskDestination.TrimEnd('\') -eq [IO.Path]::GetPathRoot($taskDestination).TrimEnd('\')) {
    throw 'Choose an application directory below the volume root'
}
$taskDestination = $taskDestination.TrimEnd('\')
if (Test-Path -LiteralPath $taskDestination) {
    $taskFolder = Get-Item -LiteralPath $taskDestination -Force
    if (-not $taskFolder.PSIsContainer -or ($taskFolder.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'The installation directory must be a regular directory'
    }
}
if ($taskDestination -eq $taskSource) { throw 'Install into a separate directory from the extracted package' }
if (Test-Path -LiteralPath (Join-Path $taskDestination 'network-service.owner')) {
    throw 'Uninstall the network service before updating this directory'
}
$taskNames = @("$taskApp.exe",'uninstall-client.ps1','THIRD_PARTY_NOTICES.md','LIBAOM-LICENSE.txt','LIBAOM-PATENTS.txt')
if (-not $RemoteOnly) {
    $taskNames += @('netgo-agent.exe','wintun.dll','WINTUN-LICENSE.txt','WINTUN-README.md')
}
if ($NetworkService) { $taskNames += 'network-service.ps1' }
foreach ($taskName in $taskNames) {
    $taskFile = Get-Item -LiteralPath (Join-Path $taskSource $taskName) -Force
    if ($taskFile.PSIsContainer -or ($taskFile.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Invalid package file: $taskName"
    }
}
# Refuse unrelated files and redirected destinations before copying anything.
$taskManifest = Join-Path $taskDestination 'install-manifest.json'
$taskExisting = $null
if (Test-Path -LiteralPath $taskManifest) {
    $taskFile = Get-Item -LiteralPath $taskManifest -Force
    if ($taskFile.PSIsContainer -or ($taskFile.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Invalid existing installation manifest'
    }
    $taskExisting = Get-Content -LiteralPath $taskManifest -Raw | ConvertFrom-Json
    if ($taskExisting.app -cne $taskApp -or $taskExisting.networkService -ne $false -or
        $taskExisting.files -isnot [array] -or $taskExisting.files.Count -ne $taskNames.Count -or
        @(Compare-Object -ReferenceObject $taskNames -DifferenceObject $taskExisting.files -CaseSensitive).Count) {
        throw 'The destination contains a different installation'
    }
}
foreach ($taskName in $taskNames) {
    $taskPath = Join-Path $taskDestination $taskName
    if (Test-Path -LiteralPath $taskPath) {
        $taskFile = Get-Item -LiteralPath $taskPath -Force
        if (-not $taskExisting -or $taskFile.PSIsContainer -or ($taskFile.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Refusing to overwrite an unowned file: $taskName"
        }
    }
}
foreach ($taskProcess in @(Get-CimInstance Win32_Process | Where-Object { $_.Name -in @("$taskApp.exe",'netgo-agent.exe') })) {
    if ($taskProcess.ExecutablePath -and (Split-Path -Parent $taskProcess.ExecutablePath) -eq $taskDestination) {
        throw "Exit NetGo and stop its network service before updating (PID $($taskProcess.ProcessId))"
    }
}
if ($NetworkService) {
    Initialize-NetGoService $taskLayout
} else {
    New-Item -ItemType Directory -Force -Path $taskDestination | Out-Null
}

$taskRegistered = $false
try {
    foreach ($taskName in $taskNames) {
        Copy-Item -LiteralPath (Join-Path $taskSource $taskName) -Destination (Join-Path $taskDestination $taskName) -Force
    }
    if ($NetworkService) {
        [IO.File]::WriteAllText($taskLayout.Marker, $taskLayout.Owner, [Text.Encoding]::ASCII)
        $taskNames += 'network-service.owner'
    }
    $taskShortcut = if (-not $NoShortcuts) { Join-Path ([Environment]::GetFolderPath('Programs')) "$taskApp.lnk" }
    [ordered]@{app=$taskApp;files=$taskNames;shortcut=$taskShortcut;networkService=[bool]$NetworkService} |
        ConvertTo-Json -Depth 3 | Set-Content -LiteralPath (Join-Path $taskDestination 'install-manifest.json') -Encoding utf8
    if ($NetworkService) {
        Register-NetGoNetworkService $taskLayout
        $taskRegistered = $true
    }
    if ($taskShortcut) {
        $taskShell = New-Object -ComObject WScript.Shell
        $taskLink = $taskShell.CreateShortcut($taskShortcut)
        $taskLink.TargetPath = Join-Path $taskDestination "$taskApp.exe"
        $taskLink.WorkingDirectory = $taskDestination
        $taskLink.Description = if ($RemoteOnly) { 'NetGo Remote' } else { 'NetGo' }
        $taskLink.Save()
    }
} catch {
    if ($NetworkService) {
        if ($taskRegistered) { Remove-NetGoNetworkService $taskLayout }
        # Only the new, protected program directory belongs to this transaction.
        # Preserve state and never remove a service binary if removal failed.
        if (-not (Get-NetGoNetworkService)) {
            Assert-NetGoProtectedDirectory $taskDestination $taskLayout.Owner
            foreach ($taskName in $taskNames + @('network-service.owner','install-manifest.json')) {
                $taskFile = Join-Path $taskDestination $taskName
                if (Test-Path -LiteralPath $taskFile -PathType Leaf) { Remove-Item -LiteralPath $taskFile -Force }
            }
            Remove-NetGoEmptyDirectory $taskDestination
        }
    }
    throw
}
Write-Output (Join-Path $taskDestination "$taskApp.exe")
if ($NetworkService) {
    Write-Output 'Installed the automatic network service for this account. Import site profiles and sign in again. Desktop sharing needs separate authorization after sign-in.'
} else {
    Write-Output 'Installed for the current user. Login startup and screen sharing require separate authorization in the app.'
}
