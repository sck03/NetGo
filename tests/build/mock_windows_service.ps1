# Appended only to the disposable full package by test_windows_install.py.
# No service, ACL, registry or system directory is modified by these tests.
function Get-NetGoServiceLayout {
    $root = (Resolve-Path -LiteralPath $env:NETGO_MOCK_SERVICE).Path
    $directory = Join-Path $root 'Program Files\NetGo'
    $data = Join-Path $root 'ProgramData\NetGoNetwork'
    $sid = 'S-1-5-21-123-456-789-1010'
    $acl = Get-NetGoDirectoryAcl $sid
    if (-not $acl.AreAccessRulesProtected -or $acl.GetAccessRules($true, $false, [Security.Principal.SecurityIdentifier]).Count -ne 3) { throw 'Unexpected DACL' }
    $privateAcl = Get-NetGoDirectoryAcl
    if (-not $privateAcl.AreAccessRulesProtected -or $privateAcl.GetAccessRules($true, $false, [Security.Principal.SecurityIdentifier]).Count -ne 2) { throw 'Unexpected state DACL' }
    [pscustomobject]@{
        Name='NetGoNetwork'
        Owner=$sid
        Directory=$directory
        Data=$data
        State=Join-Path $data 'State'
        Control=Join-Path $data 'Control'
        Marker=Join-Path $directory 'network-service.owner'
        Identity=Join-Path $data 'State\owner.sid'
        Command='"' + (Join-Path $directory 'netgo-agent.exe') + '" --windows-service'
    }
}

function Assert-NetGoProtectedDirectory([string]$Path, [string]$Reader) {
    if (-not (Test-Path -LiteralPath $Path -PathType Container)) { throw 'Missing protected directory' }
    if (-not ([IO.Path]::GetFullPath($Path)).StartsWith($env:NETGO_MOCK_SERVICE+'\')) { throw 'Outside fixture' }
}

function New-NetGoProtectedDirectory([string]$Path, [string]$Reader) {
    if ($env:NETGO_MOCK_DIR_FAIL -eq (Split-Path -Leaf $Path)) { throw 'Simulated directory failure' }
    New-Item -ItemType Directory -Path $Path | Out-Null
    Assert-NetGoProtectedDirectory $Path $Reader
}

function Get-ItemProperty { }
function Remove-ItemProperty { throw 'Unexpected startup change' }

function Get-CimInstance($ClassName, $Filter) {
    if ($ClassName -eq 'Win32_Process') { return }
    if ($ClassName -ne 'Win32_Service' -or $Filter -cne "Name='NetGoNetwork'") { throw 'Unexpected SCM query' }
    $file = Join-Path $env:NETGO_MOCK_SERVICE 'registered.txt'
    if (Test-Path -LiteralPath $file) {
        [pscustomobject]@{ PathName=[IO.File]::ReadAllText($file); StartName='LocalSystem'; State='Running' }
    }
}

function New-Service($Name, $BinaryPathName, $StartupType, $DisplayName, $Description) {
    if ($Name -cne 'NetGoNetwork' -or $StartupType -ne 'Automatic') { throw 'Invalid registration' }
    [IO.File]::WriteAllText((Join-Path $env:NETGO_MOCK_SERVICE 'registered.txt'), $BinaryPathName)
}

function Start-Service($Name, $ErrorAction) {
    if ($env:NETGO_MOCK_FAIL) { throw 'Simulated startup failure' }
    if ($Name -ne 'NetGoNetwork') { throw 'Unexpected service start' }
}

function Stop-Service($Name, $ErrorAction) {
    if ($Name -ne 'NetGoNetwork') { throw 'Unexpected service stop' }
    [IO.File]::WriteAllText((Join-Path $env:NETGO_MOCK_SERVICE 'stopped.txt'), $Name)
}

function Invoke-CimMethod($InputObject, $MethodName) {
    if ($MethodName -cne 'Delete' -or -not (Test-Path -LiteralPath (Join-Path $env:NETGO_MOCK_SERVICE 'stopped.txt'))) {
        throw 'Unexpected service deletion'
    }
    Remove-Item -LiteralPath (Join-Path $env:NETGO_MOCK_SERVICE 'registered.txt')
    [pscustomobject]@{ ReturnValue=0 }
}
