# Third-party components

Exact Rust dependencies and checksums are recorded in Cargo.lock; npm dependencies in package-lock.json; Android dependencies in apps/android/gradle/libs.versions.toml. Preserve each dependency's license when distributing binaries. This document does not relicense upstream source.

| Component | Use | License / distribution material |
| --- | --- | --- |
| GPUI / GPUI Kit / GPUI Component | Shared Rust desktop presentation | Apache-2.0; preserve upstream notices |
| Tokio, Axum, Hyper, tower | Async runtime and HTTP | MIT; preserve individual crate notices |
| rustls, AWS-LC, webpki | Rust TLS and cryptography | Apache-2.0 / ISC and individual dependency notices |
| BoringTun 0.7.1 | Rust WireGuard protocol engine | BSD-3-Clause |
| tun-rs | Native tunnel device adapter | Apache-2.0 |
| rusqlite / bundled SQLite | Transactional local storage | MIT / SQLite public domain |
| ed25519-dalek, RustCrypto, argon2, zeroize | Authentication, password verification, clearing temporary buffers, tickets and sealed receipts | MIT / Apache-2.0, individual crate licenses |
| [libaom](https://aomedia.googlesource.com/aom/) 3.15.3 / libaom-sys 0.18.1 | Desktop AV1 encoder and decoder on Windows and macOS | BSD-2-Clause and Alliance for Open Media Patent License 1.0. These ZIPs include LIBAOM-LICENSE.txt and LIBAOM-PATENTS.txt |
| yuv / fast_image_resize | Color conversion and desktop scaling | BSD-3-Clause or Apache-2.0 / MIT or Apache-2.0 |
| windows / objc2 / jni | OS API bindings and Android JNI | MIT or Apache-2.0 / MIT / MIT or Apache-2.0 |
| arboard / ashpd / zbus / x11rb | Clipboard, portals and desktop integration | Individual MIT or dual MIT and Apache-2.0 licenses |
| tray-icon / muda / ksni | Native tray, menu and Linux StatusNotifier integration | MIT or Apache-2.0; preserve individual crate notices |
| notify / notify-types | Desktop window activation for repeated launches | CC0-1.0 / MIT or Apache-2.0 |
| windows-service | Optional Windows network service lifecycle | MIT or Apache-2.0 |
| Wintun 0.14.1 | Windows TUN driver | Official signed binary; distribute its LICENSE.txt and README. Prebuilt binary terms differ from source licensing |
| Vue / Vite / TypeScript | Web management interface and build | MIT / MIT / Apache-2.0 and npm dependency notices |
| GStreamer Rust bindings | Linux media pipelines | MIT or Apache-2.0 |
| GStreamer / PipeWire / X11 | Linux runtime, desktop capture, audio and codecs | Distribution-provided libraries and plugins. License and codec availability depend on the distribution and plugin set |
| Jetpack Compose / Kotlin | Android native UI | Apache-2.0 and Android dependency notices |
| instant-acme | DNS-01 certificate provisioning | Apache-2.0 |

Windows media uses Windows Graphics Capture / D3D11 / Media Foundation / WASAPI supplied by Windows. Apple media uses ScreenCaptureKit / VideoToolbox / AudioToolbox / AVFoundation / ApplicationServices supplied by the OS. Android uses the system MediaCodec API. Zed, RustDesk and Sunshine were used as architecture and interaction references; the GPUI frontend and Rust business modules are project code.

GPUI and native media have transitive dependencies beyond this overview. Release maintainers must distribute applicable full license texts and corresponding source materials, especially for distribution-provided codecs and Wintun. The repository retains its original project license status; this notice does not add a project license.
