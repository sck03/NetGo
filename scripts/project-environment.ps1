param([switch]$NoApply)

function Get-NetGoProjectEnvironment {
    $taskRoot=Split-Path -Parent $PSScriptRoot
    $taskCache=Join-Path $taskRoot '.cache\toolchain'
    $taskTemporary=Join-Path $taskCache 'tmp'
    [ordered]@{
        TEMP=$taskTemporary
        TMP=$taskTemporary
        TMPDIR=$taskTemporary
        npm_config_cache=Join-Path $taskCache 'npm-cache'
        PIP_CACHE_DIR=Join-Path $taskCache 'pip-cache'
        PYTHONPYCACHEPREFIX=Join-Path $taskCache 'python-cache'
        GRADLE_USER_HOME=Join-Path $taskCache 'gradle'
        ANDROID_USER_HOME=Join-Path $taskCache 'android-user'
        CARGO_HOME=Join-Path $taskCache 'cargo'
        CARGO_TARGET_DIR=Join-Path $taskCache 'cargo-target'
    }
}

function Set-NetGoProjectEnvironment {
    $taskEnvironment=Get-NetGoProjectEnvironment
    foreach($taskPath in @($taskEnvironment.Values | Sort-Object -Unique)){
        [IO.Directory]::CreateDirectory($taskPath)|Out-Null
    }
    foreach($taskName in $taskEnvironment.Keys){
        [Environment]::SetEnvironmentVariable($taskName,$taskEnvironment[$taskName],'Process')
    }
    $taskTools=Join-Path (Split-Path -Parent $PSScriptRoot) '.tools'
    $taskCompiler=Join-Path $taskTools 'windows-sdk\fxc.exe'
    if(Test-Path -LiteralPath $taskCompiler -PathType Leaf){$env:GPUI_FXC_PATH=$taskCompiler}
    $taskNode=Join-Path $taskTools 'node-v26.15.1-win-x64'
    if((Test-Path -LiteralPath (Join-Path $taskNode 'node.exe')) -and $taskNode -notin ($env:PATH -split ';')){
        $env:PATH="$taskNode;$env:PATH"
    }
    $taskNasm=Join-Path $taskTools 'nasm-3.02'
    if((Test-Path -LiteralPath (Join-Path $taskNasm 'nasm.exe')) -and $taskNasm -notin ($env:PATH -split ';')){
        $env:PATH="$taskNasm;$env:PATH"
    }
    if(-not (Get-Command perl -ErrorAction SilentlyContinue)){
        $taskGit = Get-Command git -ErrorAction SilentlyContinue
        if($taskGit){
            $taskGitBin = Join-Path (Split-Path -Parent (Split-Path -Parent $taskGit.Source)) 'usr\bin'
            if(Test-Path -LiteralPath (Join-Path $taskGitBin 'perl.exe')){$env:PATH="$env:PATH;$taskGitBin"}
        }
    }
}
if(-not $NoApply){Set-NetGoProjectEnvironment}
