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

The runner saves four JSON runs by default, machine/compiler/source metadata and its build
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

The runner alternates phase order in an ABBA sequence. Runs 2 and 3 use
`--reverse` to measure JSON before typed input and buffer reuse before fresh
allocation. Both input paths run 2,000 warm-up iterations before either
measurement. Compare phases by `name` since their positions reflect execution order.

The two 600-frame phases both use a 3:1 producer/consumer ratio followed by a
pause in consumption for 120 frames. The baseline allocates every frame. The
reuse phase can reclaim one buffer when a pending frame is replaced. Compare allocation counts and
fill/publish percentiles across runs on the same machine. Each run shares one
process and its lifetime peak. The probe has no frame pacing and excludes
codecs, color conversion, network transport, OS input, GPU upload and display.
Measure end-to-end latency, presented frame intervals and mobile power on real
devices under a controlled streaming workload.

## Windows click and video loopback

Use an isolated interactive Windows test desktop with one unlocked display.
This opt-in test captures the display and sends real clicks to its own foreground
window. Leave the keyboard and pointer untouched. Run the following from the
checkout in that session only.

```powershell
. .\scripts\project-environment.ps1
$env:NETGO_LATENCY_PROBE = '1'
try {
    cargo test --locked --release -j 1 -p netgo-media --test remote-input-host latency::click_to_decoded_change -- --ignored --test-threads=1
} finally {
    Remove-Item Env:NETGO_LATENCY_PROBE -ErrorAction SilentlyContinue
}
```

The test uses a temporary peer identity and loopback port 29994. A foreground
check gates each input. After eight warm-up clicks, it alternates the two
dispatch methods in ABBA order. Each has 100 samples. The target changes color
after receiving the button release. The viewer waits for all three receipts and
the corresponding decoded color before the next click. Timing starts at input
submission and uses one monotonic clock. Results go to
`.cache/tests/input-latency/latency.json`. No captured frames are saved.

Compare the target release time, last acknowledgment, decoded color change,
first decoded frame and inter-frame intervals under the same load. These timings
include the Windows message pump and H.264 loopback. Display presentation,
physical input hardware, a real network and mobile power require separate tests.
