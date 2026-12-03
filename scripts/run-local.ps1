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
    # A globally installed npm.cmd prefers its sibling node.exe over PATH.
    # Invoke the CLI with our selected Node so a partial local toolchain cannot
    # silently run npm under a different Node version.
    if($taskCommand -in @('npm','npm.cmd','npx','npx.cmd')){
        $taskShim=(Get-Command $taskCommand -ErrorAction Stop).Source
        $taskCLI=Join-Path (Split-Path -Parent $taskShim) ('node_modules\npm\bin\'+($taskCommand -replace '\.cmd$','')+'-cli.js')
        if(-not(Test-Path -LiteralPath $taskCLI -PathType Leaf)){throw "npm CLI unavailable beside $taskShim"}
        & node $taskCLI @taskCommandArguments
    }else{
        & $taskCommand @taskCommandArguments
    }
    $taskExitCode=$LASTEXITCODE
} finally {
    foreach($taskName in $taskSaved.Keys){
        [Environment]::SetEnvironmentVariable($taskName,$taskSaved[$taskName],'Process')
    }
    Pop-Location
}
exit $taskExitCode
