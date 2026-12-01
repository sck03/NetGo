# Run a targeted development command with project-owned caches and temporary data.
$ErrorActionPreference='Stop'
if($args.Count -eq 0){throw 'Usage: ./scripts/run-local.ps1 <command> [arguments...]'}
$taskCommand=$args[0]
$taskCommandArguments=@()
if($args.Count -gt 1){$taskCommandArguments=$args[1..($args.Count-1)]}
$taskRoot=Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'project-environment.ps1') -NoApply
$taskSaved=@{}
foreach($taskName in @('PATH') + @( (Get-NetGoProjectEnvironment).Keys )){
    $taskSaved[$taskName]=[Environment]::GetEnvironmentVariable($taskName,'Process')
}
$taskExitCode=1
Push-Location -LiteralPath $taskRoot
try {
    Set-NetGoProjectEnvironment
    $taskLock=Get-Content -LiteralPath (Join-Path $taskRoot 'upstream/versions.lock.json') -Raw | ConvertFrom-Json
    $taskTools=@('.tools/bin','.tools/go/bin',('.tools/node-v'+$taskLock.toolchain.node+'-win-x64')) |
        ForEach-Object { Join-Path $taskRoot $_ } | Where-Object { Test-Path -LiteralPath $_ -PathType Container }
    $env:PATH=(@($taskTools)+@($env:PATH)) -join [IO.Path]::PathSeparator
    $global:LASTEXITCODE=0
    & $taskCommand @taskCommandArguments
    $taskExitCode=$LASTEXITCODE
} finally {
    foreach($taskName in $taskSaved.Keys){
        [Environment]::SetEnvironmentVariable($taskName,$taskSaved[$taskName],'Process')
    }
    Pop-Location
}
exit $taskExitCode
