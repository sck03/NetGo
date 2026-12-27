# NetGo

NetGo 是自托管的局域网接入与远程桌面项目。服务端、网络引擎、客户端业务逻辑和远程传输全部使用 Rust。Windows、Linux、macOS 桌面界面统一使用 GPUI；Android 保持 Kotlin / Jetpack Compose，iOS 保持 SwiftUI / NetworkExtension。

当前版本为 **0.4.0**，API 协议 3、数据库 schema 11。项目尚未生产部署，已删除旧 Go、NetBird、Dex、frp、Caddy、旧桌面界面与旧版本迁移链，不支持旧数据库或旧客户端。

功能包括本地账号与设备认证、资源授权、WireGuard 隧道、可选互联网出口、远程观看与键鼠控制、剪贴板、文件传输、可信设备授权、站点管理台、审计诊断、备份恢复、VPS 配对和 DDNS。原生媒体适配层只处理系统采集、编解码和输入；权限、会话、文件与网络逻辑归 Rust。

| 模块 | 职责 |
| --- | --- |
| crates/domain | 模型、校验、协议与签名票据 |
| crates/store | SQLite 与事务仓储接口 |
| crates/service | 账号、策略、Axum API、部署和管理命令 |
| crates/platform / network | 系统存储、时钟、TUN、WireGuard 与路由 |
| crates/core / sdk | 共享客户端、远程引擎、桌面 IPC、移动 C ABI |
| apps/desktop | GPUI 桌面应用 |
| apps/android / apple | 原生移动客户端 |
| apps/ui / packages/ui | 站点 Web 管理台 |
| packages/platform-media | 原生媒体适配 |

构建入口为 `python -B scripts/build-rust.py --target <目标>`，支持 windows、linux-client、linux-server、vps、macos、android、ios。Windows 命令通过 `scripts/run-local.ps1` 运行，缓存和下载工具保存在项目内。依赖固定在 Cargo.lock、package-lock.json 和 Android 版本目录中；直接依赖使用核对过的最新稳定版，兼容例外见构建文档。

- [架构与扩展边界](docs/ARCHITECTURE.zh-CN.md)
- [前端设计规范](docs/DESIGN.zh-CN.md)
- [构建说明](docs/BUILD_CLIENTS.zh-CN.md)
- [部署与运维](docs/OPERATIONS.zh-CN.md)
- [重构状态与验证边界](docs/RUST_REWRITE.zh-CN.md)
- [第三方组件](THIRD_PARTY_NOTICES.md)

原生平台 CI 和真实设备网络验收是不同的验证层次。Windows 本机检查不能替代 Linux、macOS、Android、iOS 的原生构建与权限测试；当前已执行的检查与待验收范围在重构状态文档中逐项记录。
