# Third-party components

Exact Rust dependencies and checksums are recorded in Cargo.lock; npm dependencies in package-lock.json; Android dependencies in apps/android/gradle/libs.versions.toml. Preserve each dependency's license when distributing binaries. This document does not relicense upstream source.

| Component | Use | License / distribution material |
| --- | --- | --- |
| GPUI / GPUI Kit / GPUI Component | Shared Rust desktop presentation | Apache-2.0; preserve upstream notices |
| Tokio, Axum, Hyper, tower | Async runtime and HTTP | MIT; preserve individual crate notices |
| rustls, AWS-LC, webpki | Rust TLS and cryptography | Apache-2.0 / ISC and individual dependency notices |
| BoringTun 0.7.1 | Rust WireGuard protocol engine | BSD-3-Clause |
| tun-rs | Native tunnel device adapter | MIT |
| rusqlite / bundled SQLite | Transactional local storage | MIT / SQLite public domain |
| ed25519-dalek, RustCrypto, argon2 | Authentication, tickets and sealed receipts | MIT / Apache-2.0, individual crate licenses |
| rathole 0.5.0 | Optional Noise reverse tunnel to VPS | Apache-2.0; retain matching release source and license |
| nlohmann/json 3.12.0 | Desktop media adapters | MIT; pinned header checksum |
| Wintun 0.14.1 | Windows TUN driver | Official signed binary; distribute its LICENSE.txt and README. Prebuilt binary terms differ from source licensing |
| GCC runtime | Windows native media runtime | GPL with GCC Runtime Library Exception |
| Vue / Vite / TypeScript | Web management interface and build | MIT and npm dependency notices |
| GTK4 / GLib / GStreamer / X11 / XTest | Linux native media, portal and input | Distribution shared libraries, individual LGPL / MIT licenses |
| FFmpeg | Linux H.264 decode and pixels | Distribution shared libraries; LGPL / GPL depends on distribution configuration. Preserve source and copyright obligations |
| Jetpack Compose / Kotlin | Android native UI | Apache-2.0 and Android dependency notices |
| instant-acme | DNS-01 certificate provisioning | Apache-2.0 |

Windows media uses DXGI / D3D11 / Media Foundation / WASAPI supplied by Windows. Apple media uses ScreenCaptureKit / VideoToolbox / AVFoundation / ApplicationServices supplied by the OS. Zed, RustDesk and Sunshine were used as architecture and interaction references; the GPUI frontend and Rust business modules are project code. No old Go upstream runtime is distributed.

GPUI and native media have transitive dependencies beyond this overview. Release maintainers must distribute applicable full license texts and corresponding source materials, especially for distribution-provided codecs and Wintun. The repository retains its original project license status; this notice does not add a project license.
