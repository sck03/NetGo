param([switch]$NoApply)

function Get-NetGoProjectEnvironment {
    $taskRoot=Split-Path -Parent $PSScriptRoot
    $taskCache=Join-Path $taskRoot '.cache\toolchain'
    $taskTemporary=Join-Path $taskCache 'tmp'
    [ordered]@{
        GOCACHE=Join-Path $taskCache 'go-build'
        GOPATH=Join-Path $taskCache 'go'
        GOMODCACHE=Join-Path $taskCache 'go\pkg\mod'
        GOBIN=Join-Path $taskRoot '.tools\bin'
        GOTMPDIR=$taskTemporary
        TEMP=$taskTemporary
        TMP=$taskTemporary
        TMPDIR=$taskTemporary
        npm_config_cache=Join-Path $taskCache 'npm-cache'
        PIP_CACHE_DIR=Join-Path $taskCache 'pip-cache'
        PYTHONPYCACHEPREFIX=Join-Path $taskCache 'python-cache'
        GRADLE_USER_HOME=Join-Path $taskCache 'gradle'
        ANDROID_USER_HOME=Join-Path $taskCache 'android-user'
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
}
if(-not $NoApply){Set-NetGoProjectEnvironment}
