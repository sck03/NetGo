# Reproducible development artifacts only. Audit manifests are retained.
[CmdletBinding()]
param(
    [switch]$Apply,
    [string[]]$ReviewedPaths=@(),
    [switch]$IncludeTestData,
    [switch]$IncludeToolchains,
    [ValidatePattern('^[a-zA-Z0-9][a-zA-Z0-9_-]{0,63}$')]
    [string]$AuditName='rust-rewrite'
)
$ErrorActionPreference='Stop'
$taskRoot=[IO.Path]::GetFullPath((Split-Path -Parent $PSScriptRoot))
$taskPrefix=$taskRoot.TrimEnd('\','/')+[IO.Path]::DirectorySeparatorChar
$taskAudit=Join-Path $taskRoot ".cache/cleanup/$AuditName"
foreach($taskDirectory in @('.cache','.cache/cleanup',".cache/cleanup/$AuditName")){
    $taskDir=Join-Path $taskRoot $taskDirectory
    if((Test-Path -LiteralPath $taskDir) -and ((Get-Item -LiteralPath $taskDir -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)){throw "Linked audit path: $taskDir"}
}
New-Item -ItemType Directory -Force -Path $taskAudit | Out-Null
$taskTracked=@(& git -C $taskRoot ls-files --cached --others --exclude-standard)
if($LASTEXITCODE -ne 0){throw 'Cannot inspect Git ownership'}
[string[]]$taskTargets=if($ReviewedPaths.Count){$ReviewedPaths}else{@('node_modules','.cache/toolchain/tmp','.cache/toolchain/npm-cache')}
if($IncludeTestData){$taskTargets+=@('.cache/tests','.cache/review')}
if($IncludeToolchains){$taskTargets+=@('.cache/toolchain/cargo-target','.cache/toolchain/cargo')}
$taskPlan=@()
foreach($taskRelative in ($taskTargets|Sort-Object -Unique)){
    $taskNormalized=$taskRelative.Replace('\','/').TrimEnd('/')
    if($taskNormalized -match '(^|/)([.]{1,2}|[^/]*[. ])(/|$)|:|//'){throw "Invalid cleanup path: $taskRelative"}
    $taskLegacyOutputs=@('dist/windows-client','dist/windows-client.zip','dist/remote-windows-amd64','dist/windows-amd64','internal/webui/dist','cmd','internal','upstream')
    # Match the build entry point's output names, including extracted packages.
    # Never accept an arbitrary directory supplied under dist.
    $taskRelease=$taskNormalized -cmatch '^dist/NetGo(?:Remote)?-[0-9]+[.][0-9]+[.][0-9]+(?:-[0-9A-Za-z.-]+)?(?:[+][0-9A-Za-z.-]+)?-(?:windows|linux-client|linux-server|vps|macos)-(?:amd64|arm64|x86_64)(?:[.]zip)?$'
    $taskMobileOutput=$taskNormalized -cin @('dist/android-client','dist/ios-client','dist/macos-client')
    $taskJvmCrash=$taskNormalized -cmatch '^apps/android/(?:hs_err|replay)_pid[0-9]+[.]log$'
    if(-not $taskRelease -and -not $taskMobileOutput -and -not $taskJvmCrash -and $taskNormalized -notin $taskLegacyOutputs -and $taskNormalized -notmatch '^([.]cache/(?!cleanup(?:/|$)).+|[.]tools/.+|node_modules|apps/android/(?:[.]gradle|[.]kotlin|[.]cxx|build|app/(?:build|[.]cxx))|apps/ui/dist)$'){throw "Not a generated artifact: $taskNormalized"}
    $taskPath=[IO.Path]::GetFullPath((Join-Path $taskRoot $taskRelative))
    if(-not $taskPath.StartsWith($taskPrefix,[StringComparison]::OrdinalIgnoreCase)){throw "Outside checkout: $taskPath"}
    if(-not(Test-Path -LiteralPath $taskPath)){continue}
    if($taskTracked|Where-Object {$_ -eq $taskNormalized -or $_.StartsWith($taskNormalized+'/')}){throw "Source or unignored data in cleanup: $taskPath"}
    $taskCurrent=Get-Item -LiteralPath $taskPath -Force
    while($taskCurrent -and $taskCurrent.FullName -ne $taskRoot){if($taskCurrent.Attributes -band [IO.FileAttributes]::ReparsePoint){throw "Linked path: $taskPath"};$taskCurrent=if($taskCurrent.PSIsContainer){$taskCurrent.Parent}else{$taskCurrent.Directory}}
    $taskFiles=@(if(Test-Path -LiteralPath $taskPath -PathType Container){Get-ChildItem -LiteralPath $taskPath -Force -Recurse -ErrorAction Stop})
    if($taskNormalized -in @('cmd','internal','upstream') -and @($taskFiles | Where-Object {-not $_.PSIsContainer}).Count){throw "Legacy directory still contains files: $taskPath"}
    if($taskFiles|Where-Object {$_.Attributes -band [IO.FileAttributes]::ReparsePoint}){throw "Linked content: $taskPath"}
    if($taskNormalized -notmatch '^\.cache/(tests|toolchain|review)(/|$)' -and
       (@(Get-Item -LiteralPath $taskPath -Force)+$taskFiles | Where-Object {-not $_.PSIsContainer -and $_.Name -match '\.(sqlite3?|db)(-wal|-shm|-journal)?$'})){
        throw "Database outside build or test data: $taskPath"
    }
    $taskBytes=if((Get-Item -LiteralPath $taskPath).PSIsContainer){[long](($taskFiles|Where-Object {-not $_.PSIsContainer}|Measure-Object Length -Sum).Sum)}else{[long](Get-Item -LiteralPath $taskPath).Length}
    $taskPlan += [PSCustomObject]@{Path=$taskPath;Relative=$taskNormalized;Bytes=$taskBytes}
}
$taskPlan=@($taskPlan|Where-Object {$taskCandidate=$_;-not @($taskPlan|Where-Object {$_.Path -ne $taskCandidate.Path -and $taskCandidate.Path.StartsWith($_.Path+[IO.Path]::DirectorySeparatorChar,[StringComparison]::OrdinalIgnoreCase)}).Count})
function Test-ExternalRustBuild($taskProcess, $taskProcesses, $taskRoot) {
    $taskFamily=[Collections.Generic.HashSet[uint32]]::new()
    [void]$taskFamily.Add($taskProcess.ProcessId)
    do {
        $taskAdded=$false
        foreach($taskChild in $taskProcesses){
            if($taskFamily.Contains($taskChild.ParentProcessId) -and $taskFamily.Add($taskChild.ProcessId)){$taskAdded=$true}
        }
    } while($taskAdded)
    $taskCommands=@($taskProcesses|Where-Object {$taskFamily.Contains($_.ProcessId)}|ForEach-Object {($_.ExecutablePath+' '+$_.CommandLine).Replace('/','\')})
    if($taskCommands|Where-Object {$_.IndexOf($taskRoot,[StringComparison]::OrdinalIgnoreCase) -ge 0}){return $false}
    $taskOutputs=@(foreach($taskCommand in $taskCommands){
        foreach($taskMatch in [regex]::Matches($taskCommand,'(?:^|\s)--out-dir(?:=|\s+)(?:"([^"]+)"|(\S+))')){
            if($taskMatch.Groups[1].Success){$taskMatch.Groups[1].Value}else{$taskMatch.Groups[2].Value}
        }
    })
    # Only an absolute compiler output can prove a foreign build. Unknown
    # ownership keeps the conservative guard, including Cargo without children.
    if(-not $taskOutputs.Count){return $false}
    foreach($taskOutput in $taskOutputs){
        if($taskOutput -notmatch '^(?:[a-zA-Z]:\\|\\\\[^\\]+\\[^\\]+\\)'){return $false}
        try {$taskResolved=[IO.Path]::GetFullPath($taskOutput)}catch{return $false}
        if($taskResolved.Equals($taskRoot,[StringComparison]::OrdinalIgnoreCase) -or
           $taskResolved.StartsWith($taskRoot+[IO.Path]::DirectorySeparatorChar,[StringComparison]::OrdinalIgnoreCase)){return $false}
        $taskAncestor=$taskResolved
        try {
            while($taskAncestor){
                if((Test-Path -LiteralPath $taskAncestor) -and
                   ((Get-Item -LiteralPath $taskAncestor -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)){return $false}
                $taskAncestor=[IO.Path]::GetDirectoryName($taskAncestor)
            }
        }catch{return $false}
    }
    return $true
}
if($Apply){
    # Include arbitrary test executable names, not just known applications.
    $taskProcesses=@(Get-CimInstance Win32_Process|Where-Object {$_.ProcessId -ne $PID})
    $taskRustBusy=@{}
    foreach($taskProcess in $taskProcesses|Where-Object {$_.Name -match '^(cargo|rustc|rustup)[.]exe$'}){
        $taskRustBusy[$taskProcess.ProcessId]=-not (Test-ExternalRustBuild $taskProcess $taskProcesses $taskRoot)
    }
    foreach($taskItem in $taskPlan){foreach($taskProcess in $taskProcesses){
        $taskCommand=($taskProcess.ExecutablePath+' '+$taskProcess.CommandLine).Replace('/','\')
        # Cargo's target/registry paths are inherited through the environment and
        # may be absent from its command line. Exclude proven foreign build trees.
        $taskCargoBusy=$taskItem.Relative -match '^\.cache/toolchain(?:/|$)' -and $taskRustBusy[$taskProcess.ProcessId]
        if($taskCargoBusy -or $taskCommand.IndexOf($taskItem.Path.Replace('/','\'),[StringComparison]::OrdinalIgnoreCase) -ge 0){throw "In use: $($taskItem.Path), PID $($taskProcess.ProcessId)"}
    }}
    $taskPlan|ConvertTo-Json -Depth 4|Set-Content -LiteralPath (Join-Path $taskAudit 'deletion-log.json') -Encoding utf8
    foreach($taskItem in $taskPlan){
        $taskResolved=[IO.Path]::GetFullPath($taskItem.Path)
        if(-not $taskResolved.StartsWith($taskPrefix,[StringComparison]::OrdinalIgnoreCase)){throw 'Cleanup path changed'}
        # Delete leaves first: Windows can leave empty CMake directories behind
        # when Remove-Item recursively deletes the entire tree in one call.
        $taskRootEntry=Get-Item -LiteralPath $taskResolved -Force
        if($taskRootEntry.Attributes -band [IO.FileAttributes]::ReparsePoint){throw 'Cleanup path changed'}
        if(-not $taskRootEntry.PSIsContainer){Remove-Item -LiteralPath $taskResolved -Force -ErrorAction Stop;continue}
        $taskRemaining=@(Get-ChildItem -LiteralPath $taskResolved -Force -Recurse -ErrorAction Stop | Sort-Object { $_.FullName.Length } -Descending)
        foreach($taskEntry in $taskRemaining){
            if(-not $taskEntry.FullName.StartsWith($taskResolved+[IO.Path]::DirectorySeparatorChar,[StringComparison]::OrdinalIgnoreCase) -or ($taskEntry.Attributes -band [IO.FileAttributes]::ReparsePoint)){throw 'Cleanup content changed'}
            Remove-Item -LiteralPath $taskEntry.FullName -Force -ErrorAction Stop
        }
        Remove-Item -LiteralPath $taskResolved -Force -ErrorAction Stop
    }
}else{$taskPlan|ConvertTo-Json -Depth 4|Set-Content -LiteralPath (Join-Path $taskAudit 'cleanup-plan.json') -Encoding utf8}
$taskPlan|Format-Table Relative,Bytes -AutoSize
[PSCustomObject]@{Applied=[bool]$Apply;Targets=$taskPlan.Count;LogicalBytes=[long](($taskPlan|Measure-Object Bytes -Sum).Sum)}
