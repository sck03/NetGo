# 0006 — Shared remote hosts, GPU media and explicit desktop exchange

Date: 2026-11-26. Status: implemented; physical-device acceptance pending.

2026-12-24 update: viewer ABI is 4 and host ABI is 5. The host consent callback can return a per-connection trusted-grant expiry; site sessions use their signed lease. The viewer takes a per-session capability mask (view is required) and reports zero input bytes when idle. Direct connections use a separate identity and explicit host consent, never the site ticket path. The shared invitation builder validates an optional advertised endpoint independently of the local bind endpoint. Earlier ABI numbers below are historical.

Device ABI 1 centralizes persistent identities and trusted-peer policy. Windows,
Linux and macOS use the same bounded grants and expiry checks; their adapters own
user-scoped storage and login startup. iOS uses device-only Keychain storage and
Android uses Keystore encryption outside cloud backup. Linux/macOS direct login
recovery remains within the logged-in user desktop and its system permissions.
Changes clear resume consent. No legacy grant format is loaded. Platform build
checks and physical-device acceptance are recorded separately.

The existing VPN identity, signed short-lived ticket, TLS pin and exporter possession proof remain the authority. A shared host executor owns registration, consent, consumption, renewals and cancellation. Native adapters own OS resources, and never receive the device private key. A fresh transport key is registered on each host start. Commit b24182e on 2026-12-01 had viewer ABI 3 and host ABI 2. Later that day, commit 1442fec raised the host ABI to 3 while leaving the viewer ABI at 3. On 2026-12-14, host ABI 4 adds an optional nonblocking best-effort keyframe-request callback; the viewer ABI remains 3, and NGR2 kind 15 carries its empty request from viewer to host. Requests are rate-limited and platform adapters may decline them without terminating the authorized session. The host clipboard callback receives a command authorization probe whose context is valid only until that callback returns. Old registration payloads without transport_key are rejected.

GPU encoding follows the surface-based design used by mature streaming systems. Windows passes D3D11 NV12 surfaces to an asynchronous hardware MFT; macOS passes ScreenCaptureKit pixel buffers to VideoToolbox. Resource queues have hard limits and preserve reference-frame ordering. Linux delegates codec negotiation to installed GStreamer plugins; zero-copy negotiation across every Linux driver is not claimed.

The viewer owns retry timing, packet order and gap recovery. Asynchronous platform adapters may need a second callback to report acceptance. Retrying keeps the packet timestamp stable. Replacing a pending packet with a complete Annex B SPS/PPS/IDR access unit gives it a distinct timestamp so a late display acknowledgement cannot accept the replacement. A queue high-water mark requests a keyframe while preserving valid references. Only a dropped reference creates a gap. Recovery counts when the decoder accepts the replacement. See the [integration contract](../INTEGRATION_CONTRACT.zh-CN.md#2026-12-14-关键帧恢复补充) for timing and capacity limits.

A successful encoder control call does not guarantee an independently decodable frame. Some Windows hardware encoders omit SPS/PPS on a forced IDR. The encoder adapter owns a bounded per-instance copy of the pair and invalidates it on partial updates. The shared Annex B parser defines the restart condition for both the producer and the viewer. The [Windows probe](../../apps/windows/remote/README.md) validates a restart with a fresh decoder.

Unattended access is an explicit local setting and fresh authenticated login in a logged-in user session. Local opt-in does not replace administrator grants or system consent. The implementation does not impersonate a login-screen service or evade TCC/portal restrictions. Linux portal selection runs before host registration and uses the portal's rotating restore token when persistence is allowed.

Clipboard uses bounded, explicit text operations. File exchange uses a dedicated directory, basename-only paths, native no-follow handles, sequential acknowledged chunks and checked publication without overwrite. All platforms use the same protocol and filesystem module. The current sender permits at most eight ordered chunks in flight and four new chunks per media iteration; acknowledgements and bounded queues provide backpressure. Independent transfer QoS remains deferred. Clipboard and transfer contents are not logged.

## References checked

Public documentation and architecture were examined; no RustDesk, Sunshine, TeamViewer or proprietary implementation source was incorporated. Reference licenses do not become NetGo dependencies merely through design study. Actual linked/distributed dependencies remain listed in THIRD_PARTY_NOTICES.md.

- RustDesk: [source](https://github.com/rustdesk/rustdesk), [AGPL license](https://github.com/rustdesk/rustdesk/blob/master/LICENCE). Reference for separating remote identity, session permissions and platform adapters.
- Sunshine: [source](https://github.com/SunshineStream/Sunshine), [Windows VRAM capture backend](https://github.com/SunshineStream/Sunshine/blob/master/src/platform/windows/display_vram.cpp). Reference for GPU surface paths and platform-specific encoders; GPL implementation was not copied.
- TeamViewer: [unattended remote support](https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/remote-control/provide-unattended-remote-support/). Product reference for explicit unattended setup and account-controlled access.
- Microsoft: [hardware MFTs](https://learn.microsoft.com/en-us/windows/win32/medfound/hardware-mfts), [Direct3D 11 video](https://learn.microsoft.com/en-us/windows/win32/medfound/supporting-direct3d-11-video-decoding-in-media-foundation). Native implementation contracts.
- Apple: [ScreenCaptureKit](https://developer.apple.com/documentation/screencapturekit), [VideoToolbox](https://developer.apple.com/documentation/videotoolbox), [SMAppService](https://developer.apple.com/documentation/servicemanagement/smappservice). System APIs and permission ownership.
- freedesktop: [RemoteDesktop portal specification](https://github.com/flatpak/xdg-desktop-portal/blob/main/data/org.freedesktop.portal.RemoteDesktop.xml). Session persistence is exclusively managed by RemoteDesktop.SelectDevices for combined capture/control sessions. A restore token is consumed once and replaced by Start.

## Deferred and measurable limits

No pre-login/UAC secure-desktop host, iOS host, arbitrary filesystem access, rich clipboard, independent transfer QoS, multi-monitor switching or automatic adaptive bitrate is claimed. Linux/macOS audio hosting remains disabled. Tests inject media to verify the real protocol; actual hardware and desktop interaction require the acceptance matrix in REMOTE_HOST_FEATURES.zh-CN.md.
