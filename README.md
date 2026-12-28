# NetGo

NetGo 是自托管的局域网接入与远程桌面项目。服务端、网络引擎、客户端业务逻辑和远程传输全部使用 Rust。Windows、Linux、macOS 桌面共用 GPUI。Android 使用 Kotlin / Jetpack Compose，iOS 使用 SwiftUI / NetworkExtension，站点管理台使用 Vue。

当前版本为 **0.4.0**，站点 API 为 **3**，数据库 schema 为 **12**，远控传输协议为 **5**。三个版本独立管理。本次调整了登录、续租、会话授权与文件传输契约。请使用同一提交构建的服务、客户端和媒体库，并在空数据目录初始化站点。旧数据库不支持原地升级。

## 直接连接两台设备

**NetGo Remote 可以单独使用**。两台设备需要能直接访问对方的网络地址。独立版无需部署站点、登录账号或安装 VPN 后台服务。Windows 解压 `NetGoRemote-0.4.0-windows-amd64.zip`，保持 `NetGoRemote.exe` 与 `netgo_media.dll` 同目录，双击启动。Linux 使用 `netgo-remote`，macOS 打开 `NetGoRemote.app`。Android 提供 remote 变体，iOS 在同一应用中提供直连入口。

1. 在被共享的电脑打开「共享本机」，按平台提示选择共享屏幕，选择「开启共享」。地址留空时自动选择本机 IPv4。多网卡环境请核对显示的地址，必要时改为对方可达的本机 IP。
2. 点击「复制邀请」，通过可信渠道私下发给对方。连接方在桌面「设备与连接」或手机「设备」中粘贴完整邀请。默认仅观看，键鼠、声音、剪贴板、上传和下载可以单独申请。
3. 共享方核对请求设备和权限，可拒绝、仅允许观看或批准本次请求。可信设备可按期限授权，在「偏好设置」撤销。结束时点「停止共享」或退出程序。直连不会自动解决公网地址转换或防火墙限制。

## 站点和完整客户端

需要统一管理账号、VPN、设备授权或中继时，使用完整客户端。Windows 解压 `NetGo-0.4.0-windows-amd64.zip` 后启动 `NetGo.exe`。进入桌面「站点网络」或移动端「网络」，按需启动网络服务，导入管理员提供的站点 JSON，核对站点与证书摘要后登录。桌面在「设备与连接」、Android 和 iOS 在「设备」查看已授权的电脑。

Windows、Linux 和 macOS 可以共享本机或发起观看。Android、iOS 和 iPadOS 提供主控与文件交换功能。Web 管理台负责授权、会话管理和审计。站点网络依据网关握手与实际收包判断可用性，设备详情单独显示到目标设备的路径。

通过文件或粘贴导入的 UTF-8 配置上限为 1 MiB。地址或证书变化时请向管理员核对，再确认信任。租约有效期间遇到短时断网，客户端会尝试恢复。会话被撤销、被替换或到期后，需要手动重新连接。

代理连接、下载和视频会话没有 64 KiB 的累计流量上限。64 KiB 分别用于单个中继帧和单次控制请求的 JSON 正文。大文件及视频按块传输，远控单文件上限 1 GiB。具体边界见[架构说明](docs/ARCHITECTURE.zh-CN.md)。

完整部署还支持 WireGuard、可选互联网出口、审计诊断、备份恢复、VPS 配对和 DDNS。原生适配层处理系统采集、编解码和输入，Rust 负责权限、会话、文件与网络逻辑。

## 项目结构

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

构建入口为 `python -B scripts/build-rust.py --target <目标>`，支持 windows、linux-client、linux-server、vps、macos、android、ios。Windows 命令通过 `scripts/run-local.ps1` 运行，缓存和下载工具保存在项目内。依赖版本由 Cargo.lock、package-lock.json 和 Android 版本目录固定，兼容例外见构建文档。

- [架构与扩展边界](docs/ARCHITECTURE.zh-CN.md)
- [前端设计规范](docs/DESIGN.zh-CN.md)
- [构建说明](docs/BUILD_CLIENTS.zh-CN.md)
- [部署与运维](docs/OPERATIONS.zh-CN.md)
- [重构状态与验证边界](docs/RUST_REWRITE.zh-CN.md)
- [第三方组件](THIRD_PARTY_NOTICES.md)

各平台的构建、实际运行与网络验证范围见[验证记录](docs/RUST_REWRITE.zh-CN.md)。
