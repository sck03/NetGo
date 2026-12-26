# Windows remote desktop modules

NetGo.exe and independent NetGoRemote.exe link the interactive host and viewer, shared authorization
and TLS transport, DXGI capture, Media Foundation H.264 and WASAPI audio.
The platform adapter only owns capture, encoding, input, clipboard and UI.
The shared host in packages/remote-client owns authorization, consent, revocation,
file exchange and the listener bound to the authenticated overlay address.

The D3D11 video processor converts a borrowed Desktop Duplication BGRA surface
to a pooled NV12 surface for the hardware MFT. Media Foundation allocates four
samples initially, grows to eight and reuses each only after release. At most
four submissions can await output. Initialization allows 500 ms for the first
input slot. Hardware initialization failure selects the software encoder with
a reusable CPU staging texture. HostCapture owns capture/codec recovery separately
from the platform callback bridge. Hardware failures during streaming also fall
back to software; an outstanding submission stalled for one second requests recovery.
The GPU retains one compact NV12 picture for static-desktop IDRs, not a full-size
BGRA desktop copy. Readback occurs only for software fallback/recovery.

During streaming the host drains output and reserves an input sample before
polling DXGI without blocking. This keeps the last change on a static desktop
available when the encoder is busy. Capture follows monotonic frame deadlines.
After six unchanged intervals it checks every 100 ms. On display loss the host
retries the selected display at 250 ms intervals for up to three seconds.
Unrecoverable capture or codec errors end the session.
An IDR request can resubmit the retained picture without new desktop damage;
drivers declining live keyframe controls use a fresh software encoder.
The default `balanced` profile preserves aspect ratio up to 1280×720 and
targets 30 fps with an initial 3.072 Mbps at that resolution.

Both encoders use `encoder_control.hpp` to request rate changes and IDRs.
Some drivers omit the parameter sets on a requested IDR. `remote_h264.hpp`
retains up to 64 KiB of paired SPS/PPS per encoder instance and inserts them
after an optional AUD if the resulting packet fits the 4 MiB limit. A partial
parameter update invalidates the cached pair.

Per-session local consent is the default. Explicit unattended mode uses saved
Credential Manager credentials and a Windows login startup entry, performs a fresh
VPN login, then reopens sharing. It requires a logged-in interactive desktop.
Stop or closing the remote window disables automatic sharing; minimizing keeps
it active. Pre-login/UAC/secure-desktop control is not implemented.

Clipboard is explicit UTF-8 text, at most 8192 bytes. File exchange uses the local
Exchange directory, a basename-only protocol, 32 KiB acknowledged chunks, checked
temporary-file publication and no overwrite. The same files/exchange modules serve
all native clients. View-only never grants clipboard or files implicitly; each
capability must be independently granted by the administrator.

The viewer preserves server host status, supports view-only/audio selection,
F11 fullscreen and letterboxed input mapping. File/clipboard operations are in
the toolbar menu. An inactive viewer's file menu opens the local exchange folder.
RemoteWindow owns each window's state and joined workers. Sharing and viewer/file
actions live in remote_window_sharing.cpp and remote_window_viewer.cpp; layout and
painting stay in remote_window_ui. No mutable process-global remote UI state remains.

Run `ctest --test-dir .cache/native-build --output-on-failure` after a native
build there. Only the synthetic `netgo-video-probe --check` runs under CTest.
The following manual modes require an interactive desktop and capture one
frame in memory without saving an image.

- `netgo-video-probe --run` reads the DXGI surface back for software encoding.
- `netgo-video-probe --gpu` requires a hardware MFT and disables fallback.

All three video probe modes repeat one image for 30 samples with fixed 20 fps timestamps and a
3 Mbps target. The GPU mode also paces submissions in real time. The probe
requests a keyframe halfway through, classifies output by timestamp and starts
a fresh decoder at the first subsequent complete IDR. Check `keyframe_request`,
`idr_after` and `fresh_decode` together. A driver may decline the request.
Elapsed time does not measure continuous capture, network or display latency.

For a manual motion test, configure CMake with `-DNETGO_CAPTURE_PROBE=ON` and
build `netgo-motion-probe`. Run `netgo-motion-probe.exe balanced` or
`netgo-motion-probe.exe fast` only on an isolated 1280×720 interactive desktop.
It covers the screen with a numbered pattern for ten seconds and requires a
hardware encoder. The probe prints counters and keeps all images in memory.
`changes` counts nonzero decoded sequence numbers different from the preceding
one, including the first valid number. Each capture loop sleeps 8 ms. Live
session polling, network transfer and viewer presentation are outside the test.

See [remote host features](../../../docs/REMOTE_HOST_FEATURES.zh-CN.md) for scope and acceptance limits.
