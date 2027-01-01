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

The frame probe runs two 600-frame phases in a fixed order. Both use a 3:1
producer/consumer ratio, followed by a pause in consumption for 120 frames.
The baseline allocates every frame. The second phase can reuse one buffer
returned when a pending frame was replaced. Compare allocation counts and
fill/publish percentiles across runs on the same machine. Each run shares one
process and its lifetime peak. The probe has no frame pacing and excludes
codecs, color conversion, network transport, OS input, GPU upload and display.
Measure end-to-end latency, presented frame intervals and mobile power on real
devices under a controlled streaming workload.
