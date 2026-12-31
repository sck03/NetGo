# Remote queue performance probe

This fixed-load microbenchmark uses the production `InputQueue` and compiles the
desktop `Frames` source directly. It measures queue operations, overload recovery
and ownership transfer of 1920×1080 BGRA buffers. Assertions check that the load
actually encounters backpressure, coalesces moves and replaces stale frames.
The JSON phase includes `Value` cloning and conversion to typed input; parsing a
JSON byte stream is outside that phase.

From the checkout in PowerShell:

```powershell
. .\scripts\project-environment.ps1
.\tests\performance\run.ps1
```

The runner saves three JSON runs, machine/compiler/source metadata and its build
log under `.cache/tests/performance/`. It records other Cargo/rustc processes
present at the start of each run so shared-workstation contention is visible.

The example uses the workspace release profile, including `panic=abort`, so it
reuses the application's optimized dependency artifacts instead of compiling a
second dependency graph for Cargo's unwinding benchmark profile. Run on an idle machine
with the same compiler, profile, input counts and hardware before comparing results.
Do not run it through a debug test executable. Percentiles are per operation and
include timer/assertion overhead. Windows process CPU time includes benchmark
bookkeeping; CPU percentage uses one logical core as 100%. RSS is a snapshot, and
the reported peak belongs to the process lifetime rather than the current phase.
Windows CPU accounting has a coarser resolution than the operation timer; ratios
for short phases can exceed 100% and should not be read as a CPU utilization claim.

The frame test has a deterministic 3:1 producer/consumer ratio; it does not pace at
a video frame rate. Its allocation/fill/publish measurement is a synthetic memory
load. It does not measure a codec, color conversion, network, operating-system
input injection, GPU upload or presentation. Queue latency is not end-to-end input
latency; taking a frame is not displaying it. Actual frame-time percentiles and
mobile power/thermal behavior require a real target and a controlled streaming
workload.
