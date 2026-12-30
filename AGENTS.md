# Project-local development files

- Keep generated test data, temporary databases, test executables, probe scripts,
  logs, screenshots, dependency caches and downloaded development tools inside
  this checkout. On this workstation the project is `E:\NetGo`; do not create
  these files in the system C: drive or the OS default temporary directory.
- On Windows, run targeted commands through `scripts/run-local.ps1`, or source
  `scripts/project-environment.ps1` in the same PowerShell process before running
  the command. Child processes must inherit that environment. Do not override it
  with paths outside the project.
- Put ad hoc tests and their outputs under `.cache/tests/<task>/`, shared caches
  and temporary data under `.cache/toolchain/`, and downloaded tools under
  `.tools/`. Use explicit project-local output paths for logs and screenshots.
  These directories are ignored by Git; keep reusable test source in `tests/`.
- Change only process-local environment variables. Do not redirect the user's
  global TEMP, profile, installed runtimes or shared system toolchains.
- For requested cleanup, review candidates and then remove unused artifacts
  automatically. Before deleting, verify that every resolved path stays inside
  this checkout, is generated or untracked, is not in use, and is not a business
  database or user data. Keep any audit manifest or deletion log under
  `.cache/cleanup/<task>/`. Do not leave final deletion to the user. Run
  `clean-workspace.ps1 -Apply` only after its dry-run scope has been reviewed.

# Transport and payload budgets

- Never apply a 64 KiB cumulative limit to a proxied connection, TCP stream,
  response, video session or transfer. Forward in bounded, reusable buffers
  with backpressure. Preserve datagram boundaries. Keep frame parsing state
  across interrupted reads and reject invalid lengths before allocating.
- Keep limits specific to the layer. `MAX_CONTROL_BODY_BYTES` covers one HTTP
  control JSON body. `MAX_DATAGRAM_BYTES` is storage for one UDP packet and
  the maximum payload of one relay frame. Neither sets a flow quota or the
  tunnel MTU. A 64 KiB buffer does not imply a 64 KiB UDP payload is routable.
- Budget native/IPC envelopes separately for metadata and JSON escaping.
  Imports accept up to 1 MiB of UTF-8 profile data. Keep desktop, mobile,
  SDK, daemon and UI validation in sync. Use distinct picture, chunk and
  whole-file limits for remote desktop. Test both an oversized frame and
  valid consecutive frames totaling more than 64 KiB when changing framing.
- References include [Tailscale DERP](https://github.com/tailscale/tailscale/blob/main/derp/derp.go),
  [shadowsocks-rust UDP](https://github.com/shadowsocks/shadowsocks-rust/blob/master/crates/shadowsocks/src/relay/udprelay/mod.rs)
  and [Xray stream copying](https://github.com/XTLS/Xray-core/blob/main/common/buf/copy.go).

# Architecture and current-version contracts

- Keep shared business rules, protocol validation, session state, permissions,
  retries and transfer scheduling in Rust. Retain thin native adapters for UI,
  system VPN services, media, input, permissions and file providers. Do not move
  platform UI into Rust merely to make the language uniform.
- Preserve the modular workspace. Domain types must not depend on UI or native
  handles; core uses safe ports; SDK/IPC boundaries adapt external representations.
  Prefer safe Rust interfaces for in-process Rust callers instead of routing them
  through C callbacks. Split modules by responsibility, not arbitrary line counts.
- Reuse domain DTOs and typed commands; wrap them with presentation-only state.
  Keep JSON parsing and string dispatch at transport boundaries. Avoid duplicate
  models and parallel state machines across UI, SDK and core.
- This is an unpublished, current-version product. Do not add compatibility paths
  for obsolete protocols. Change producers, consumers, generated contracts,
  fixtures, native headers and build metadata together; explicitly reject
  unsupported configurations rather than silently ignoring values.
- Before removing code, check callers, feature/cfg combinations, FFI/JNI exports,
  packaging, scripts and native resources. A platform-only implementation or a
  lifecycle guard is not dead code merely because the current host cannot run it.
- Network setup must have an idempotent teardown and partial-start rollback.
  Cover ordinary stop, SIGTERM, uninstall and container shutdown. Remove only
  demonstrably owned routes/rules/firewall objects; record original shared system
  settings and ownership before considering restoration.

# Cross-platform product boundaries

Maintain separate controller, host and network-role capability matrices in the
architecture/build documentation. The current baseline is:

| Target | Product/build baseline | Platform boundary |
| --- | --- | --- |
| Windows desktop | Rust GPUI, full and remote-only | Controller and host; input, capture and elevated desktops depend on runtime permissions |
| macOS desktop | Rust GPUI, Apple Silicon arm64 only, full and remote-only | Controller and host; screen recording and accessibility permissions are independent |
| Linux desktop | Rust GPUI, full and remote-only | Controller and host; X11 and Wayland/portal capabilities differ |
| Android | API 31+, arm64-v8a, full/remote flavors | Controller and file exchange; full flavor owns the system VPN adapter; no phone-host implementation today |
| iOS/iPadOS | iOS 17+, app plus PacketTunnel extension | Controller and file exchange; native VPN/lifecycle constraints; no phone-host implementation today |
| Web | Vue management UI | Accounts, policy, inventory and session administration; not a browser video/input client |
| Linux site/VPS | Rust services, amd64/arm64 | Site gateway/helper and VPS relay are distinct deployment roles |

- Update the matrix with implementation and validation when adding a capability.
  Mobile is not required to mirror desktop tray, autostart, unattended hosting or
  system route administration. Android hosting would require a separate feature
  design and explicit system authorization; do not imply general iOS input injection.
- macOS desktop builds target `aarch64-apple-darwin` only. Do not restore Intel
  macOS or Universal builds through scripts, CI matrices or packaging defaults.
  Keep architecture validation at the shared build boundary; platform adapters
  retain their existing responsibilities.
- Preserve these product differences when refactoring or following UU Remote:
  desktop clients own local sharing, trusted-device approval, tray and login-start
  integration where available; mobile clients own viewing, touch/keyboard control
  and file exchange. Do not expose desktop-only controls on mobile or label a
  build flavor as proof of a runtime capability. Android `remote` omits the VPN
  service; `full` uses the system VPN authorization. iOS uses its PacketTunnel
  extension and ends viewing on a real background transition. Web remains an
  administration surface. Keep site gateway and VPS relay deployment separate.
- Document controller capabilities, host capabilities and network/build roles in
  separate tables in architecture documentation, and keep packaging in sync.
  Unsupported controls are omitted; permission-denied or temporarily unavailable
  operations explain their actual state instead of looking like missing features.
- Enable operations using the intersection of session authorization, remote
  capability and local runtime capability. Distinguish unsupported, permission
  denied and temporarily unavailable states. OS names and successful compilation
  do not prove a capability is available. Never bypass a portal's sharing scope.
- Keep native lifecycle adapters but define common observable outcomes for
  backgrounding, lock, file picking, activity/scene recreation and disconnection.
  Release remote input on focus loss, overlays, mode changes and permission
  revocation. Stale callbacks/picker results must not revive or alter a new session.
- Probe codec configurations at runtime, including hardware/software status,
  resolution and frame-rate support. Prefer hardware decoding on mobile and
  define bounded recovery/H.264 fallback. A MIME decoder's presence alone does
  not establish acceptable real-time latency, power use or thermal behavior.

# Interaction references and verification

- Follow [DESIGN.zh-CN.md](docs/DESIGN.zh-CN.md). Use UU Remote's
  [desktop](https://uuyc.163.com/docs/control-pc-from-pc.html) and
  [mobile](https://uuyc.163.com/docs/control-pc-from-phone.html) interaction hierarchy
  as references: device list/details and an independent desktop viewer; a
  screen-first mobile viewer with adaptive, collapsible tools and keyboard UI.
  Keep NetGo branding and native accessibility conventions.
- Compare platform feature differences against mature projects rather than
  assuming identical builds: [RustDesk clients](https://rustdesk.com/docs/en/client/)
  and [Android hosting/permissions](https://rustdesk.com/docs/en/client/android/),
  [Moonlight input and streaming](https://github.com/moonlight-stream/moonlight-docs/wiki/Setup-Guide),
  and [Tailscale subnet-router roles](https://tailscale.com/docs/features/subnet-routers).
  Recheck current official docs/source before adopting a version-specific limit;
  distinguish upstream support from features NetGo actually implements. Respect
  the applicable license when reusing source; reference behavior without copying
  proprietary assets.
- Validate affected native targets before merge when changing shared contracts,
  SDK, media or platform adapters. Keep generated-contract checks, C ABI/JNI
  signature/layout checks, native compilation and runtime tests distinct; a symbol
  name comparison or standalone header compilation is not full ABI verification.
- Match verification to the change. Remote-control regressions should exercise
  permission revocation, input release, reconnect, rotation/IME, physical keyboard
  and mouse, multi-DPI/displays, sleep/resume, file providers, weak networks and
  network switching on the affected platforms. Report device/signing limitations.
- Preserve bounded queues, backpressure, generation-based callback invalidation
  and replacement of stale video frames. Optimize measured hot paths, including
  copies, allocations and color conversion; benchmark release optimization choices.
  Record comparable CPU/RSS, frame-time and input-latency percentiles, recovery time
  and mobile power/thermal behavior. Static review or contract tests alone cannot
  establish that the entire product is bug-free or smoother.
