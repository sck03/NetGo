# NetGo

NetGo 是自托管的局域网接入与远程桌面项目。服务端、网络引擎、客户端业务逻辑和远程传输全部使用 Rust。Windows、Linux、macOS 桌面共用 GPUI；macOS 仅支持 Apple Silicon（arm64），最低 macOS 14。Android 使用 Kotlin / Jetpack Compose，iOS 使用 SwiftUI / NetworkExtension，站点管理台使用 Vue。

**0.5.0** 使用站点 API **4**、数据库 schema **13** 和远控协议 **10**。请用同一提交构建站点、VPS 和客户端，在空目录初始化站点。旧协议、旧配对包和旧数据库不支持直接升级。

## 直接连接两台设备

**NetGo Remote 可以单独使用**。两台设备需要能直接访问对方的网络地址。独立版无需部署站点、登录账号或安装 VPN 后台服务。Windows 解压 `NetGoRemote-0.5.0-windows-amd64.zip`，双击 `NetGoRemote.exe`。Linux 使用 `netgo-remote`，macOS 解压 `NetGoRemote-0.5.0-macos-arm64.zip` 后打开 `NetGoRemote.app`。Android 提供 remote 变体，iOS 在同一应用中提供直连入口。

1. 在被共享的电脑打开「共享本机」，按平台提示选择共享屏幕，选择「开启共享」。地址留空时自动选择本机 IPv4。多网卡环境请核对显示的地址，必要时改为对方可达的本机 IP。
2. 点击「复制邀请」，通过可信渠道私下发给对方。连接方在桌面「设备与连接」或手机「设备」中粘贴完整邀请。默认申请观看、键鼠、声音、剪贴板和双向文件权限，可在连接前调整；实际权限以对方确认、授权策略和平台能力为准。
3. 共享方核对请求设备和权限，可拒绝、仅允许观看或批准本次请求。可信设备可按期限授权，在「偏好设置」撤销。结束时点「停止共享」或退出程序。直连不会自动解决公网地址转换或防火墙限制。

默认关闭主窗口会收起到托盘并继续共享；可在「偏好设置」关闭后台运行，改为关闭时结束连接并退出。Linux 或托盘不可用时最小化到任务栏。托盘可恢复窗口、复制直连邀请、停止共享、设置登录启动和退出。登录启动仅启动客户端，自动恢复直连共享需要单独开启并具有有效可信设备授权。Windows 包附带当前用户安装与卸载脚本，卸载保留用户数据。

桌面端参考[网易 UU 的电脑操控流程](https://uuyc.163.com/docs/control-pc-from-pc.html)，将邀请、本机共享、设备列表和详情放在工作台，连接后打开独立观看窗口。普通窗口给工具栏留出固定空间。全屏后把鼠标移至顶部中央即可唤出工具。按 **Ctrl+Alt+Shift+Z** 释放远程按键，按 **Ctrl+Alt+Shift+T** 打开传输。

移动端参考[手机操控流程](https://uuyc.163.com/docs/control-pc-from-phone.html)。直接触控按画面位置操作，可预选下一次轻点为右键。触控板模式滑动移动指针，长按拖动。双指滚动，捏合缩放，放大后双指平移。收起浮层可恢复画面操控。音频获准后可静音或重试。最近 5 次成功直连仅保存在移动应用的本次运行中，点选后仍需确认连接。结束会话后可查看原因并手动重连。

## 远控画面与编码

桌面共享端在「偏好设置」中选择 H.264（默认）或「优先 AV1」，重新开启共享后生效。观看端会报告解码能力，双方在传输画面之前协商格式。若未提供 AV1 能力或 AV1 初始化失败，使用 H.264。观看窗口显示实际编码、提交解码的帧率和视频码率；提交帧率不代表屏幕实际显示帧率。

AV1 使用开放的 [AOMedia 规范](https://aomedia.org/av1/)。Windows 和 macOS 通过 Rust 调用开源 libaom，Linux 由 GStreamer 选择可用的硬件或软件编码器。软件编码可能增加 CPU 占用。Android 和 iOS 按系统解码能力接收视频。各平台依赖与限制见[构建说明](docs/BUILD_CLIENTS.zh-CN.md)。

桌面观看工具和移动控制中心可在会话中切换自动、流畅、均衡、高清和高帧率画质。远程切换屏幕需要共享方在开启共享前单独允许，并且本次连接已获得键鼠权限；默认只共享主机选定的屏幕。屏幕选择与切换授权不会保存为下次启动的偏好。

## 站点和完整客户端

需要统一管理账号、VPN、设备授权或中继时，使用完整客户端。Windows 解压 `NetGo-0.5.0-windows-amd64.zip` 后启动 `NetGo.exe`。进入桌面「站点网络」或移动端「网络」，按需启动网络服务，导入管理员提供的站点 JSON，核对站点与证书摘要后登录。桌面在「设备与连接」、Android 和 iOS 在「设备」查看已授权的电脑。

Windows、Linux 和 macOS 可以共享本机或发起观看。Android、iOS 和 iPadOS 提供主控与文件交换功能。Web 管理台负责授权、会话管理和审计。站点网络依据网关握手与实际收包判断可用性，设备详情单独显示到目标设备的路径。

通过文件或粘贴导入的 UTF-8 配置上限为 1 MiB。地址或证书变化时请向管理员核对，再确认信任。租约有效期间遇到短时断网，客户端会尝试恢复。会话被撤销、被替换或到期后，需要手动重新连接。

代理连接、下载和视频会话没有 64 KiB 的累计流量上限。64 KiB 分别用于单个中继帧和单次控制请求的 JSON 正文。大文件及视频按块传输，远控单文件上限 1 GiB。具体边界见[架构说明](docs/ARCHITECTURE.zh-CN.md)。

完整部署还支持 WireGuard、可选互联网出口、审计诊断、备份恢复、VPS 配对和 DDNS。站点主动连接已配对的 VPS，使用 TLS 1.3 双向认证和 HTTP/2 多路复用，无需另装反向隧道程序。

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
| crates/media | Rust 桌面采集、编解码、音频、系统输入和剪贴板 |

构建入口为 `python -B scripts/build-rust.py --target <目标>`，支持 windows、linux-client、linux-server、vps、macos、android、ios。Windows 命令通过 `scripts/run-local.ps1` 运行，缓存和下载工具保存在项目内。依赖版本由 Cargo.lock、package-lock.json 和 Android 版本目录固定，兼容例外见构建文档。

- [架构与扩展边界](docs/ARCHITECTURE.zh-CN.md)
- [前端设计规范](docs/DESIGN.zh-CN.md)
- [构建说明](docs/BUILD_CLIENTS.zh-CN.md)
- [部署与运维](docs/OPERATIONS.zh-CN.md)
- [重构状态与验证边界](docs/RUST_REWRITE.zh-CN.md)
- [第三方组件](THIRD_PARTY_NOTICES.md)

各平台的构建、实际运行与网络验证范围见[验证记录](docs/RUST_REWRITE.zh-CN.md)。
