param([Parameter(Mandatory=$true)][string]$KotlinDirectory,
      [string]$Output='.cache/tests/android-transfer')
$ErrorActionPreference='Stop'
. "$PSScriptRoot/project-environment.ps1"
$taskRoot=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$taskOutput=[IO.Path]::GetFullPath((Join-Path $taskRoot $Output))
if(-not $taskOutput.StartsWith(($taskRoot+[IO.Path]::DirectorySeparatorChar),[StringComparison]::OrdinalIgnoreCase)){
    throw 'Test outputs must stay inside the project'
}
New-Item -ItemType Directory -Force -Path $taskOutput | Out-Null
# Let Java expand the compiler classpath; a Gradle lib directory repeated twice
# on the command line can exceed the Windows process argument limit.
$taskCompiler=Join-Path (Resolve-Path -LiteralPath $KotlinDirectory).Path '*'
$taskJars=(Get-ChildItem -LiteralPath $KotlinDirectory -Filter '*.jar' |
    Where-Object Name -Match '^(kotlin-stdlib|kotlinx-coroutines-core|annotations)[.-]' | ForEach-Object FullName) -join ';'
if(-not $taskJars){throw 'Kotlin standard library and coroutines jars are required'}
$taskSources=@(Get-ChildItem -LiteralPath (Join-Path $taskRoot 'tests/android/transfer_store') -Filter '*.kt' | ForEach-Object FullName)
$taskSources+=@('RemoteDownloads.kt','RemoteUpload.kt','RemoteTransfers.kt') | ForEach-Object {
    Join-Path $taskRoot "apps/android/app/src/main/kotlin/org/netgo/client/$_"
}
$taskJar=Join-Path $taskOutput 'transfer-tests.jar'
$taskJavaTemp='-Djava.io.tmpdir='+$env:TEMP
& java $taskJavaTemp -cp $taskCompiler org.jetbrains.kotlin.cli.jvm.K2JVMCompiler -no-stdlib -no-reflect -jvm-target 17 -classpath $taskJars -d $taskJar @taskSources
if($LASTEXITCODE -ne 0){throw 'Kotlin compilation failed'}
& java $taskJavaTemp -cp ($taskJar+';'+$taskJars) org.netgo.client.TransferTestKt (Join-Path $taskOutput ([guid]::NewGuid().ToString()))
if($LASTEXITCODE -ne 0){throw 'Android transfer store checks failed'}
