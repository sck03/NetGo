# Android download store regression

Compiles the actual `RemoteDownloads.kt` using the repository's Kotlin version,
the JVM standard library and coroutines. The small Android API doubles here
provide a private filesystem and a failing/successful document provider. They
are test sources only and must not be included in the application source set.

From a project-environment PowerShell session:

```powershell
./scripts/test-android-transfer.ps1 -KotlinDirectory ./.tools/kotlin-check
```

Pass a directory containing the compiler and its dependencies; this runner does
not download tools. All outputs stay in `.cache/tests`.

Checks: completed-file recovery, pending orphan removal, export failure retry,
quota reservations, rejected command cleanup and cancellation at the IO handoff.
This does not replace Android SDK compilation, Compose checks or device tests.
