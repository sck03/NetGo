# Private remote transport adapter

Both modes use TLS 1.3 over numeric IP addresses. Site mode uses the overlay
endpoint, Ed25519 host pin from the control plane and exporter binding for
device possession. Direct mode pins the host key from the NGD1 invitation and
uses a client certificate to prove possession of the independent viewer key.
The host passes the authenticated public code to the local consent policy in
`remote-client`; a completed TLS handshake is not a grant. No DNS discovery,
public relay or automatic authentication fallback is added.

Each connection belongs to one worker. Frames use a 12-byte NGR3 header (input bodies contain sequence, deadline_ms and events; NGR1/NGR2 are rejected); media
is limited to 4 MiB and control messages to 64 KiB. receive returns false without
changing the caller's message when a fragment is incomplete. It retains partial
reads and gives the entire message one 3-second deadline across polls, so media
and input loops keep running. Writes share one deadline for header and body;
permission/cancellation checks occur at least every 100 ms while waiting.

TCP_NODELAY reduces small input-message buffering. POSIX uses poll rather than
fixed-size fd_set. Linux suppresses newly generated SIGPIPE only within each
thread's TLS operation and restores the caller's signal mask. Apple uses the
socket's SO_NOSIGPIPE option. A peer disconnect reports a transport error.

The authorization timer includes suspend time: GetTickCount64 on Windows,
CLOCK_BOOTTIME on Linux/Android, mach_continuous_time on Apple. The platform
implementation is confined to this adapter; the gate's C ABI exposes no SDKs.

Real TLS tests cover pinning, exporter binding, cancellation, incomplete headers
and bodies, empty/back-to-back messages, slow fragments, a closed peer and POSIX
descriptors above 1024. Shared client tests add possession, view-only dispatch,
server clock offsets and cleanup. A protocol fixture is not a media benchmark.

Video from enqueueMedia uses kind 16 fragments of at most 32 KiB plus an eight-byte big-endian total-size/offset prefix. The receiver checks contiguous offsets and one three-second whole-picture deadline, and returns only complete Annex B packets. Interactive messages (input/release/result, renew, ping and close) can pass between fragments. The front node stays fixed while an SSL write needs retry; only a fully written fragment permits scheduling the next one behind interactive output. The retained capture buffer remains immutable until all fragments finish. TCP still has head-of-line blocking; this is bounded application scheduling, not independent channels.
