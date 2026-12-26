# Shared native remote viewer and host

Choose a factory explicitly. Both modes share the host/viewer C handles, media,
input, file exchange, cancellation and teardown. Neither mode falls back to the
other. Cancel, join the caller's worker, then destroy the handle.

## Independent direct mode

[`netgo_remote_direct.h`](include/netgo_remote_direct.h) creates an independent
identity from system randomness or a dedicated OS-protected 32-byte seed. It
never exports that seed. `ng_direct_client_create` pins the host using an NGD1
invitation. The invitation alone grants nothing. Both host factories listen on
one numeric address and require a local authorization decision after peer
authentication. Direct mode rejects the site unattended flag.

`ng_direct_host_create` takes a yes/no decision on the intersection of requested
and available permissions. Windows uses `ng_direct_host_create_selective` to
allow a subset of that intersection. The host rejects decisions that omit VIEW
or add any other permission. Media, input and file commands share the resulting
grant. Windows, Linux and macOS can remember explicit per-device grants. Saved
grants retain their original expiration on reconnect. A 15-second monotonic
heartbeat deadline bounds liveness.
See the [operator guide](../../docs/DIRECT.zh-CN.md).

## Site mode

`netgo_remote_client.h` and `netgo_remote_host.h` expose the site factories.
The application supplies authenticated control IO and the existing device
signature callback; site private keys and tokens stay outside the ABI.

The site worker checks the user/host capability intersection, reconstructs
the signed binding, pins the target Ed25519 TLS key, proves possession with
the TLS exporter, and enforces a suspend-aware monotonic ticket deadline. It
anchors only to server_unix_ms in the authenticated authorization response and
charges the entire control-request duration. It never derives trusted time
from the media peer, ticket claims, or the local wall clock. next_generation in
the inventory supplies the next controller generation, including closed sessions.
Fresh authenticated renewals recalibrate server time without resetting an expired
monotonic deadline. The LAN server and clients must be updated together for these response fields.
The monitor observes host consumption once, then renews authorization every
three seconds using the last server-issued sequence. Renewal rechecks live
permissions and must return a strictly newer active sequence; failed control IO
stops the connection. Queues and wire messages are bounded. Callbacks cannot
outlive run. Final DELETE cleanup uses a
separate bounded deadline after viewer cancellation, while the existing VPN
identity remains available.

## Shared media and commands

Video payloads are Annex B H.264. Audio kind 10 carries at most 960 frames of
48 kHz stereo PCM S16LE (3840 bytes). Audio is requested only when both peers
and the grant support it. Input JSON supports key/button/move/wheel/release
and UTF-8 text. Explicit UTF-8 clipboard exchange and file list/upload/download
commands use the shared bounded exchange module. Files use a window of at most
eight ordered chunks, cancellation, integrity checks and publication without
overwriting an existing destination; platform UI owns file selection and storage.

The viewer's `AsyncExchange` owns `Exchange` and local filesystem operations on
one resource-owning worker. Media only exchanges bounded messages; progress is coalesced,
completion events remain on the run caller, and handles close before completion.
Command deadlines retire old IDs and cancel the transfer without ending valid
media; late replies cannot corrupt a subsequent command. The host reserves one
cancellation slot beyond the eight ordinary commands. If cancellation also times
out, new commands remain paused until its late acknowledgement confirms cleanup.
Windows requests IO
cancellation for a stalled operation and on shutdown. Publication rechecks
cancellation and download authority after flush. A noncooperating filesystem
driver may outlive the 250 ms session teardown budget. Only its isolated owned
state can remain; no borrowed media or UI callback survives. See the lifetime
and process-wide worker limit below.

The TLS test fixture exercises real sockets, key pinning and possession; its
six-byte video marker tests protocol dispatch and is not a media benchmark.

Each capture stream snapshots the host's UI selection when it opens. Windows
and macOS persist the selection. Linux keeps it for the current process.
The default option uses `NETGO_REMOTE_QUALITY` from process startup (`low`,
`balanced`, `detail`, `fast`). Missing or unknown values resolve to
`balanced`, targeting 30 fps and 3.072 Mbps at 1280×720.

`remote_capture_pacing.hpp` schedules raw capture against a monotonic deadline.
The Windows host allows one short retry within an active interval, slows idle
checks and resets the schedule when a display reopens. Four consecutive late
frames reduce the target rate. A normal run of three seconds at the current
rate restores up to five fps at a time. Encoded packets keep their order.

`remote_video_flow.hpp` retries the same packet and timestamp at intervals of
at least 5 ms. A pending asynchronous display acknowledgement can return
`RETRY` without losing a reference frame. A 100 ms stall or four queued packets
triggers a keyframe request. The queue preserves packet order up to 16 packets
and 8 MiB. If an overflow breaks the reference chain, skip dependent packets
and allow 2 s for a complete Annex B SPS/PPS/IDR access unit. A replacement
for a pending packet receives a new timestamp so an old acknowledgement
cannot accept it. Replacement never extends the 2.2 s continuous stall limit.

The viewer emits local `video.stats` events every 2 s. FPS counts decoder
acceptances. Only the host echoes the viewer's one-byte ping sequence, followed
by its eight-byte monotonic clock; a matching current reply refreshes InputClock.
RTT includes scheduling and transport delays. It never renews authorization.

The host C ABI is 5 and the viewer C ABI is 4. On sustained pressure or a
reference gap the viewer sends an empty NGR3 kind-15 `keyframe_request` with
interactive priority. The first request is immediate. Repeats are limited to
one per 750 ms and platform callbacks to one per 250 ms. Windows Media
Foundation, macOS VideoToolbox and Linux GStreamer may ignore a request.
Windows HostCapture falls back to software if no complete IDR arrives within 500 ms.
Only decoder acceptance of a queued recovery frame increments `recoveries`
and resets the request timer. `remote_h264.hpp` checks the Annex B headers
and lets each Windows encoder retain its own bounded SPS/PPS pair.

`netgo_remote_device.h` (device ABI 1) owns persistent direct identities and the
shared desktop trust policy. Platform callbacks provide user-only atomic storage
and optional login startup. A corrupt or unreadable seed is never regenerated.
Grants bind the host identity, peer code, capability subset and issued/expiry
times, with at most 12 peers and 1/7/30-day durations. Grant changes clear login
recovery. Resume requires valid grants and the exact saved local endpoint;
platform adapters enforce the current user desktop and OS permissions. Each
accepted trusted session is fenced by its own wall-clock and monotonic deadline.

Input uses the shared thread-safe C/C++ queue (also used by Swift). It bounds bytes and event count, coalesces pointer movement, and releases held input on focus loss, overload or a one-second local backlog. NGR3 carries a strictly increasing sequence, a deadline in the host's monotonic clock and a validated event array. The host's accepted response supplies input_clock_ms; anchoring it on receipt conservatively includes transit delay in expiry. This clock never renews authorization. Expired batches are acknowledged as interrupted and release held keys. Input dispatch runs even while video/file output is pending. NGR1 and NGR2 are rejected; update all native peers together.


File I/O cancellation uses an isolated, resource-owning worker state. Session teardown waits up to approximately 250 ms, then releases the UI/session while a blocked kernel call retains only its own state. Workers are capped at 16 process-wide; completion frees the reservation. No borrowed UI callback or media object outlives its owner. This does not forcibly interrupt an uninterruptible filesystem syscall. `remote-owned-worker-tests` covers lifetime and capacity recovery; `remote-async-exchange-tests` covers ordered transfer and cancellation cleanup.
