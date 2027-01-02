# Shared only by the full Windows installer and uninstaller. Never install a
# system service in a caller-provided directory or run a per-user agent as one.
function Get-NetGoServiceLayout {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = [Security.Principal.WindowsPrincipal]::new($identity)
    if (-not [Environment]::Is64BitProcess -or
        -not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw 'Use an elevated 64-bit PowerShell window for the optional network service'
    }
    $sid = $identity.User.Value
    if ($sid -notmatch '^S-1-(5-21|12-1)(-\d+){4}$') { throw 'A signed-in user account is required' }
    $directory = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'NetGo'
    $data = Join-Path ([Environment]::GetFolderPath('CommonApplicationData')) 'NetGoNetwork'
    [pscustomobject]@{
        Name = 'NetGoNetwork'
        Owner = $sid
        Directory = $directory
        Data = $data
        State = Join-Path $data 'State'
        Control = Join-Path $data 'Control'
        Marker = Join-Path $directory 'network-service.owner'
        Identity = Join-Path $data 'State\owner.sid'
        Command = '"' + (Join-Path $directory 'netgo-agent.exe') + '" --windows-service'
    }
}

function Get-NetGoDirectoryAcl([string]$Reader) {
    $acl = [Security.AccessControl.DirectorySecurity]::new()
    $acl.SetAccessRuleProtection($true, $false)
    $admins = [Security.Principal.SecurityIdentifier]::new('S-1-5-32-544')
    $acl.SetOwner($admins)
    foreach ($sid in @('S-1-5-18', $admins.Value, $Reader)) {
        if (-not $sid) { continue }
        $rights = if ($sid -eq $Reader) { 'ReadAndExecute' } else { 'FullControl' }
        $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new(
            [Security.Principal.SecurityIdentifier]::new($sid), $rights,
            'ContainerInherit,ObjectInherit', 'None', 'Allow'))
    }
    $acl
}

function Assert-NetGoProtectedDirectory([string]$Path, [string]$Reader) {
    $item = Get-Item -LiteralPath $Path -Force
    if (-not $item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Expected a regular protected directory: $Path"
    }
    $expected = Get-NetGoDirectoryAcl $Reader
    $actual = Get-Acl -LiteralPath $Path
    if ($actual.GetSecurityDescriptorSddlForm('Owner,Access') -cne
        $expected.GetSecurityDescriptorSddlForm('Owner,Access')) {
        throw "Unexpected ownership or permissions: $Path"
    }
}

function New-NetGoProtectedDirectory([string]$Path, [string]$Reader) {
    if (Test-Path -LiteralPath $Path) { throw "Directory already exists: $Path" }
    $acl = Get-NetGoDirectoryAcl $Reader
    $directory = [IO.DirectoryInfo]::new($Path)
    if ($PSVersionTable.PSEdition -eq 'Core') {
        [IO.FileSystemAclExtensions]::Create($directory, $acl)
    } else {
        $directory.Create($acl)
    }
    try {
        Assert-NetGoProtectedDirectory $Path $Reader
    } catch {
        # Remove only the empty directory created here, never a link or tree.
        Remove-NetGoEmptyDirectory $Path
        throw
    }
}

function Remove-NetGoEmptyDirectory([string]$Path) {
    $item = Get-Item -LiteralPath $Path -Force -ErrorAction SilentlyContinue
    if ($item -and $item.PSIsContainer -and -not ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -and
        -not @(Get-ChildItem -LiteralPath $Path -Force).Count) {
        [IO.Directory]::Delete($item.FullName, $false)
    }
}

function Assert-NetGoServiceData($Layout) {
    Assert-NetGoProtectedDirectory $Layout.Data $Layout.Owner
    Assert-NetGoProtectedDirectory $Layout.State
    Assert-NetGoProtectedDirectory $Layout.Control $Layout.Owner
    if (([IO.File]::ReadAllText($Layout.Identity)).Trim() -cne $Layout.Owner) {
        throw 'The retained network configuration belongs to a different account'
    }
}

function Get-NetGoNetworkService {
    Get-CimInstance -ClassName Win32_Service -Filter "Name='NetGoNetwork'"
}

function Initialize-NetGoService($Layout) {
    if (Get-NetGoNetworkService) { throw 'Uninstall the existing NetGo network service before upgrading' }
    if (Test-Path -LiteralPath $Layout.Directory) { throw 'The service application directory must be new' }
    if (Test-Path -LiteralPath $Layout.Data) {
        Assert-NetGoServiceData $Layout
    } else {
        # No existing data belongs to this transaction. Publish the identity
        # only after all ACLs have been checked so a failed install is retryable.
        $created = [Collections.Generic.Stack[string]]::new()
        $identityCreated = $false
        try {
            New-NetGoProtectedDirectory $Layout.Data $Layout.Owner
            $created.Push($Layout.Data)
            New-NetGoProtectedDirectory $Layout.State
            $created.Push($Layout.State)
            New-NetGoProtectedDirectory $Layout.Control $Layout.Owner
            $created.Push($Layout.Control)
            $file = [IO.File]::Open($Layout.Identity, 'CreateNew', 'Write', 'None')
            $identityCreated = $true
            try {
                $bytes = [Text.Encoding]::ASCII.GetBytes($Layout.Owner)
                $file.Write($bytes, 0, $bytes.Length)
            } finally {
                $file.Dispose()
            }
            Assert-NetGoServiceData $Layout
        } catch {
            if ($identityCreated) { Remove-Item -LiteralPath $Layout.Identity -Force }
            while ($created.Count) { Remove-NetGoEmptyDirectory $created.Pop() }
            throw
        }
    }
    New-NetGoProtectedDirectory $Layout.Directory $Layout.Owner
}

function Remove-NetGoNetworkService($Layout) {
    Assert-NetGoProtectedDirectory $Layout.Directory $Layout.Owner
    Assert-NetGoServiceData $Layout
    if (([IO.File]::ReadAllText($Layout.Marker)).Trim() -cne $Layout.Owner) {
        throw 'The network service owner must match the installation account'
    }
    $service = Get-NetGoNetworkService
    if (-not $service) { return }
    if ($service.PathName -cne $Layout.Command -or $service.StartName -ne 'LocalSystem') {
        throw 'The registered service does not match this installation'
    }
    if ($service.State -ne 'Stopped') {
        Stop-Service -Name $Layout.Name -ErrorAction Stop
    }
    $result = Invoke-CimMethod -InputObject $service -MethodName Delete
    if ($result.ReturnValue -ne 0) { throw "Could not unregister the service: $($result.ReturnValue)" }
}

function Register-NetGoNetworkService($Layout) {
    New-Service -Name $Layout.Name -BinaryPathName $Layout.Command -StartupType Automatic -DisplayName 'NetGo Network' -Description 'NetGo site networking for the installation account. Desktop sharing runs separately after sign-in.' | Out-Null
    try {
        Start-Service -Name $Layout.Name -ErrorAction Stop
    } catch {
        Remove-NetGoNetworkService $Layout
        throw
    }
}
