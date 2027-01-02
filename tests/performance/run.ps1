param(
    [string]$OutputDirectory='.cache/tests/performance',
    [ValidateRange(1,10)][int]$Repetitions=4
)
$ErrorActionPreference='Stop'
$taskRoot=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
. (Join-Path $taskRoot 'scripts/project-environment.ps1')
$taskOutput=[IO.Path]::GetFullPath((Join-Path $taskRoot $OutputDirectory))
$taskPrefix=$taskRoot.TrimEnd('\','/')+[IO.Path]::DirectorySeparatorChar
if(-not $taskOutput.StartsWith($taskPrefix,[StringComparison]::OrdinalIgnoreCase)){
    throw 'Benchmark output must stay inside the checkout.'
}
[IO.Directory]::CreateDirectory($taskOutput)|Out-Null
Push-Location -LiteralPath $taskRoot
try {
    $taskCompilerLog=Join-Path $taskOutput 'build.log'
    $taskArtifacts=@(& cargo build --locked --release -j 1 -p netgo-desktop --example remote-pipeline --message-format=json 2> $taskCompilerLog)
    if($LASTEXITCODE){throw "Benchmark compilation failed. See $taskCompilerLog"}
    $taskExecutable=@($taskArtifacts | ForEach-Object {
        $taskMessage=ConvertFrom-Json -InputObject $_
        if($taskMessage.reason -eq 'compiler-artifact' -and $taskMessage.target.name -eq 'remote-pipeline' -and $taskMessage.executable){
            $taskMessage.executable
        }
    })[-1]
    if(-not $taskExecutable){throw 'Cargo did not report a benchmark executable.'}
    $taskMetadata=[ordered]@{
        measured_at_utc=[DateTime]::UtcNow.ToString('o')
        commit=(& git rev-parse HEAD)
        dirty_paths=@(& git status --short)
        command='cargo build --locked --release -j 1 -p netgo-desktop --example remote-pipeline'
        release_overrides=[ordered]@{
            level=$env:CARGO_PROFILE_RELEASE_OPT_LEVEL
            lto=$env:CARGO_PROFILE_RELEASE_LTO
            codegen_units=$env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS
            panic=$env:CARGO_PROFILE_RELEASE_PANIC
        }
        compiler=@(& rustc -Vv)
        cpu=@(Get-CimInstance Win32_Processor | Select-Object Name,NumberOfCores,NumberOfLogicalProcessors)
        os=(Get-CimInstance Win32_OperatingSystem | Select-Object Caption,Version,TotalVisibleMemorySize)
        executable=$taskExecutable
        executable_sha256=(Get-FileHash -Algorithm SHA256 -LiteralPath $taskExecutable).Hash
        source_sha256=@('tests/performance/pipeline.rs','crates/core/src/remote/input.rs','apps/desktop/src/runtime/frames.rs','Cargo.toml' |
            ForEach-Object {Get-FileHash -Algorithm SHA256 -LiteralPath $_ | Select-Object Path,Hash})
        runs=@()
    }
    for($taskIndex=1;$taskIndex -le $Repetitions;$taskIndex++){
        $taskBefore=@(Get-Process -Name cargo,rustc -ErrorAction SilentlyContinue | Select-Object ProcessName,Id,CPU)
        $taskRunPath=Join-Path $taskOutput "run-$taskIndex.json"
        $taskArguments=@(if($taskIndex % 4 -in 2,3){'--reverse'})
        $taskRunText=@(& $taskExecutable @taskArguments)
        if($LASTEXITCODE){throw "Benchmark run $taskIndex failed."}
        $taskRunJson=$taskRunText -join "`n"
        $null=ConvertFrom-Json -InputObject $taskRunJson
        [IO.File]::WriteAllText($taskRunPath,$taskRunJson+"`n")
        $taskMetadata.runs+=@{file=$taskRunPath;arguments=$taskArguments;compilers_present_at_start=$taskBefore}
    }
    $taskMetadataPath=Join-Path $taskOutput 'metadata.json'
    [IO.File]::WriteAllText($taskMetadataPath,($taskMetadata|ConvertTo-Json -Depth 6)+"`n")
    Write-Output "Saved $Repetitions runs and machine/source metadata to $taskOutput"
} finally {
    Pop-Location
}
