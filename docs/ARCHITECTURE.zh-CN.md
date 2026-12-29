# Rust 架构

采用单仓库 Cargo workspace 和模块化单体服务。业务服务依赖 domain 与仓储接口，SQLite、系统 helper、HTTP、移动 ABI 和 GPUI 都是边界适配器。新增功能优先扩展独立业务模块，避免 UI 直接访问数据库或执行系统命令。

```mermaid
flowchart LR
  D[GPUI 桌面] --> C[core 共享客户端]
  M[Kotlin / Swift 原生移动] --> S[sdk Rust JNI / C ABI]
  S --> C
  C --> N[network / platform]
  C --> R[Rust 远程会话引擎]
  D --> A[media 桌面媒体与系统输入]
  D --> R
  S --> R
  A --> P[系统媒体 API / GStreamer / libaom]
  C --> H[Axum HTTP]
  W[Vue 管理台] --> H
  H --> B[账号 / 租约 / 资源 / 远程授权]
  B --> Q[Repository / UnitOfWork]
  Q --> DB[SQLite]
  B --> G[本地特权 helper]
  G --> N
```

当前站点 API、存储 schema、远控协议分别为 4、13、6。版本由 [domain](../crates/domain/src/lib.rs) 定义，构建清单和生成器直接读取。服务与客户端不保留旧协议分支。

## 存储与服务

`domain` 定义业务模型，`store` 实现 Repository / UnitOfWork。SQLite 使用 WAL、一个串行写连接和两个轮询分配的读连接。只读事务不能注册提交后任务。业务记录用强类型序列化，SQL 元数据提供索引和外键。只接受当前 schema，旧库需保留在独立目录。

[策略交付](../crates/service/src/sessions.rs)分为两步。事务内生成带修订号的策略快照，提交成功后按提交顺序交给 helper。提交失败不会调用 helper。等待 helper 时已经释放写连接，读取和无关写入可以继续。交付失败时请求清空网关策略，并对刚分配的租约或远控预留执行补偿清理。此时数据库已提交，不能将接口错误当作整笔事务回滚。下一轮对账会检查实际运行状态和策略修订号。

[查询模块](../crates/store/src/query.rs)集中维护主机、授权、当前会话、历史记录与过期对象的 SQL。每页展示 50 条的查询多取一条，用第 51 条判断是否还有下一页。历史按创建时间和 ID 排序，过期清理分批读取。主机指标采样与业务事务分开。

主机清单只附带本页电脑上的会话。管理员通过 `GET /netgo/v4/admin/remote/sessions` 独立查询全站未关闭且未过期的会话。`scope` 可取 `all`（默认）、`active`（已激活）或 `pending`（等待接入或确认）。查询先按状态筛选，再利用每台主机最多一个未关闭会话的约束，以主机 ID 作为 `after` 游标。返回结果批量补全本页的主控账号和主机名称。概览按 `active` 统计，用户并发配额计算该用户在全站的全部活动会话。

站点共享通过 `PUT /netgo/v4/remote/host` 注册。心跳和停止使用注册时的设备 ID 和本次启动标识 `boot`。共享任务退出时先回收心跳线程与监听，再向同一路径发送带 `id` 和 `boot` 的 `DELETE`。服务端仅停用匹配的当前实例，保留主机和授权。重复停用不增加修订号，旧实例的心跳或停止请求不影响新的共享。注册和停用只查询本机的未关闭会话，存在预留时同步回收并在提交后更新网关策略。

设备、凭据和会话按账号或设备 ID 查询。网络对端通过有效租约关联，避免每次心跳加载整张设备表。过期清理会同时回收失效凭据及无凭据的管理台临时设备。管理台登录不占终端配额。

只延长租期时，服务端与租约一起保存待同步标记，在每 5 秒运行的清理任务中合并下发。授权改变、有效期缩短和撤销同步处理。网关健康要求策略版本一致、策略已应用、网络任务运行中且未处于恢复状态。[Linux helper](../crates/service/src/bin/netgo-helper.rs)监督网络任务，异常后清理旧任务和规则，以 1 至 32 秒的退避间隔尝试恢复。恢复后由服务重新下发策略。专用 nftables 表在同一批指令内替换。

Axum 监听器最多同时执行 64 次 TLS 握手，每次限时 5 秒。控制服务在 Unix 上响应 SIGTERM 和中断信号。HTTP 分发、视图构建、远控清单、授权和会话生命周期各自维护。网络层按职责拆分[对端索引](../crates/network/src/peers.rs)、[策略匹配](../crates/network/src/policy.rs)、[路由计算](../crates/network/src/routing.rs)、[任务管理](../crates/network/src/workers.rs)和[可达性](../crates/network/src/health.rs)。数据路径复用已解析的地址及访问规则。

## 配对与中继

站点和中继使用独立身份。[配对](../crates/service/src/deployment.rs)把站点证书写入中继配置，把中继证书写入站点候选配置。站点上行证书及私钥只留在站点侧。备份与恢复在[归档模块](../crates/service/src/deployment/archive.rs)中处理，校验档案条目、大小、TLS 身份和配置后发布。

[站点](../crates/service/src/relay/site.rs)主动连接 VPS 的 TCP 27000，使用双向认证的 TLS 1.3 和 HTTP/2。中继在连接上发起 CONNECT，只能选择控制通道与 WireGuard 数据报通道。目标端点来自站点配置。新上行完成认证后才能接管，失联后按 1 至 30 秒退避重连。

[中继入口](../crates/service/src/relay.rs)支持分离端口和共用 443。共用时由 rustls 解析可跨多条记录的 ClientHello，按完整 ALPN 标识分流。站点 HTTPS 通道先回放读取的前缀，再双向转发。128 KiB 只限定握手期间缓存的前缀。端口与操作步骤见[部署说明](OPERATIONS.zh-CN.md)。

## 跨端契约

[HostSummary 和 HostStatus](../crates/domain/src/inventory.rs)定义主机列表。普通用户的 `capabilities` 为主机能力与有效授权的交集，管理台显示主机本身的能力。`status` 区分 disabled、offline、vpn_disconnected、busy 和 ready，`desktop_scope` 使用 logged_in_user。用户端还需检查 `connect_error` 和观看权限。站点切换后丢弃旧请求结果，同 ID 更新覆盖前一条，撤销观看权限的主机从列表移除。

服务端测试将 Rust 序列化的主机与[共享样本](../tests/contracts/remote-inventory.json)逐项比较。Web、Kotlin、Swift 和 Rust 消费同一份样本。会话保留申请权限和策略上限。主机在采集初始化成功后提交确认，服务端同时记录激活时间和最终生效的权限子集。未激活时管理接口返回零权限。管理台将主机确认与生效权限分行展示，区分明确拒绝和未记录确认。历史记录和当前会话都解析主控账号。

[契约生成器](../scripts/generate-contracts.py)从选定的 Rust 结构体、权限位、大小常量、[连接样本](../tests/contracts/connection.json)和[状态文案](../assets/i18n/remote-status.json)生成 TypeScript 模型及移动端常量、连接状态集合、错误翻译、PeerHealth 和 TransferProgress。移动主机清单仍由平台解析器读取。调整字段后运行生成器，再以 `--check` 校验。桌面直接使用 Rust 模型。

[源码检查](../scripts/check-rust.py)核对 Web 请求清单与 Rust 路由、SDK 头文件与 Rust 导出名称。签名和内存布局仍由平台编译与联调验证。站点列表只返回 ID、名称、来源和 CA 摘要。iOS 主应用使用 SDK 的 `ng_profile_validate` 离线校验配置。主应用和隧道扩展使用共享 Keychain 访问组处理记住的登录信息，设备私钥由扩展单独保管。

## 通信边界

| 层次 | 限制和行为 |
| --- | --- |
| VPN 和代理流量 | TUN MTU 为 1280 字节。TCP 持续读写，UDP 保留报文边界。真实可用载荷取决于路径 MTU 和协议开销。 |
| UDP 与 TLS 中继 | `MAX_DATAGRAM_BYTES` 为 64 KiB，限定单个数据报缓冲区与中继帧负载。连接可连续承载多帧。 |
| 控制面 | `MAX_CONTROL_BODY_BYTES` 限定单次 HTTP 请求的 JSON 正文和普通本机请求，均为 64 KiB。 |
| SDK 与本机 IPC | 导入配置最多 1 MiB，配置和远程命令的外层 JSON 独立预留转义及元数据空间，最多为对应正文预算的两倍加 4096 字节。 |
| 远程桌面 | 单幅编码画面最多 4 MiB，画面分片与文件块均为 32 KiB，单文件最多 1 GiB。 |

[中继读写模块](../crates/network/src/relay.rs)由客户端和服务端共用。解析器先检查长度，再复用负载缓冲区。等待网络事件时即使读取被打断，下一次也会从未读完的帧头或负载继续。变更时同时验证连续大帧、读取中断和超长帧拒绝。

## 媒体协商与显示

[远控引擎](../crates/core/src/remote/engine.rs)通过 [Controller 和 Sharer](../crates/core/src/remote/ports.rs) 调用媒体与授权接口。桌面在 Rust 中直接组合 `core` 和 [media](../crates/media/src/lib.rs)。Android SDK 以 Rust JNI 绑定 Kotlin，iOS 通过 C ABI 调用 Rust 静态库。系统选屏、权限提示和移动端硬件解码仍使用平台 API。

观看端声明 AV1 解码能力，共享端同时检查编码偏好。默认 H.264，协商 AV1 时先初始化采集和播放，启动失败允许一次 H.264 回退。串流开始后不会静默改变编码。H.264 使用 Annex B，AV1 使用低开销 OBU 结构，限制为 Main、8 位、4:2:0。[序列头校验](../crates/domain/src/media/av1.rs)检查尺寸与已协商的格式。缺失参考帧时请求可独立解码的关键帧，尺寸变化时丢弃未装完的旧画面。

桌面采集按比例缩放到偶数尺寸，不放大原屏。画质预设上限为 540p15、720p30、1080p30 或 720p60，竖屏按短边与长边换算。AV1 目标码率取同档 H.264 的 75%，实际带宽和延迟受画面内容、编码器与网络影响。Windows 和 macOS 使用 libaom 实时模式，最多 4 个工作线程。Linux 在 GStreamer 中按可用性尝试硬件和软件管线。旧版 `av1enc` 可能忽略强制关键帧请求，因此编码器同时配置约一秒一次的周期关键帧，供解码恢复使用。

解码有独立线程，队列满时归还原始压缩包给播放调度器重试。GPUI 只缓存一张待显示图像，下一帧未到时保留当前纹理。切换解码器同时废弃旧回调和旧待显示帧。全屏工具栏叠加在视频上，鼠标移入和移出不会改变画面布局。Windows 由系统捕获光标，X11 由采集源合成，避免在主控端重复绘制。

## 连接和资源生命周期

输入进度由 `media::Keys` 记录，Rust `Sharer::input_progress` 提供可选查询，调度和回执仍由 core 管理。文本失败回执的可选 `processed` 表示本事件已完成的 Unicode scalar 数量，不能按 UTF-8 字节或 UTF-16 单元截断。成功输入由 core 计算全文数量；未知进度省略字段，客户端保留原文。C ABI 未增加必需回调，外部适配器可保留默认未知进度。各端只在回执 ID 匹配且用户未修改待发原文时裁去已完成前缀。

core 输入队列拥堵时废弃旧 generation、释放按键并回报 `remote_input_full`，视频会话继续。输入时限按整批文本长度累加预算，普通键鼠仍为一秒；桌面和移动文字编辑器最多等待三十秒。媒体统计 `submitted_fps` 记录提交到异步解码器的帧数，不代表屏幕实际显示帧率。

客户端只有一个连接所有者，使用 generation、停止信号和任务回收控制重连。取消断开操作不会丢失尚未回收的任务。[连接建立](../crates/core/src/client/bootstrap.rs)在探测前订阅网络变化。所有候选拨号共享站点证书和 TLS 身份，候选地址只负责拨号。切网时使旧连接池和对端路径失效。桌面通过带凭证的 IPC 调用后台网络服务，GPUI 不以管理员身份运行。

[连接维护模块](../crates/core/src/client/maintenance.rs)按 5 秒周期续租，错过的周期直接跳过。续租请求合并端点更新、对端同步与中继票据刷新。端点平时每 60 秒刷新，切网和任务恢复时提前探测。[拓扑标识](../crates/service/src/plan.rs)不包含每轮变化的时间戳，未变化时省略完整拓扑。TUN 按实际路由、地址、访问规则和 DNS 变化重建，显示名变更不触发重建。全隧道排除外层控制和中继地址。

[桌面路由适配器](../crates/network/src/routing/native.rs)在阻塞任务中创建网络设备并应用路由与 DNS。Linux 每次安装前读取一次 IPv4 路由表以检查前缀冲突。配置中途失败时尝试撤销本次 DNS 设置并逆序删除已安装的路由。移动端通过各自的系统 VPN 接口配置网络。

每秒采样网关与各对端的握手、最近收包、路径和延迟。TUN 就绪后进入 `negotiating`，网关可达才进入 `connected`，网关可达但部分对端不可达时为 `degraded`。初次等待超过 15 秒或已连通后失联进入 `recovering`。只有 `connected` 和 `degraded` 可发起新的站点远控。短时断网可在租约有效期内恢复。租约被撤销、替换或已到期时需显式重连。启动失败和正常断开共用网络停止及租约释放流程。

直连和站点会话都执行共享方实际批准的权限，续约只能缩减。站点票据绑定会话、主机启动标识、密钥和序列。连接预留由[生命周期模块](../crates/core/src/remote/engine/lifecycle.rs)管理，拒绝、取消、初始化失败和正常结束都执行释放。共享端保持同一握手任务直到完成或停止，周期计时器不会重新开始握手。输入有期限、确认和失焦释放。登录后恢复直连共享、直连可信设备和站点免确认分别处理。

文件传输使用带元数据的二进制块，一个窗口最多 4 块。上传在窗口末端确认，下载在窗口内并行发出读取请求。取消与数据包走同一有序队列，进度、取消和结果按任务 ID 关联。目录按文件名游标继续读取。控制、音视频与文件数据分开排队，使用有界队列施加背压。

远控引擎将[传输任务](../crates/core/src/remote/engine/transfers.rs)与[续约监控](../crates/core/src/remote/engine/monitor.rs)从媒体循环拆出。续约结果通道容量为 1，无变化的成功心跳不入队。停止时唤醒并回收线程，原生回调上下文必须保留到 Rust shutdown 成功。视频有数据即提交解码，解码器繁忙时再按定时器重试。桌面只保留最新待显示帧，按传输 ID 合并进度，独立消费剪贴板和输入回执。

[被控端输入任务](../crates/core/src/remote/engine/host_input.rs)使用容量为 8 的独立有界队列，逐批执行输入与发送回执，原生输入繁忙时不阻塞媒体循环。释放输入会递增 generation，使正在重试和已排队的旧输入失效；停止会话时先撤销输入许可，再唤醒并回收任务。命令在入队前匹配明确的权限表，未知命令直接拒绝，不继承剪贴板权限。

[可信设备存储](../crates/core/src/remote/device.rs)先在状态副本上变更，再应用启动项并持久化，成功后才替换内存状态。持久化失败会尝试恢复原启动项，避免界面已显示记住或撤销而实际文件未更新。

桌面 `runtime` 隔离平台服务、媒体对象生命周期和回调。GPUI 的独立观看窗口管理输入焦点和渲染资源。移除会话句柄会取消任务、唤醒待确认请求并在后台回收线程。关闭观看窗口只停止对应的观看任务。默认关闭主窗口将收起到托盘并保留共享；Linux 或托盘不可用时最小化到任务栏，保留恢复入口。本地偏好可将关闭主窗口改为显式退出；登录后台启动仍直接收起，不受关闭偏好影响。应用全局所有者持有工作区，不依赖窗口可见性。显式退出停止观看和共享并等待回收，最多等待 3 秒。原生托盘通过容量为 32 的事件通道通知 UI，不轮询。

服务端网络 helper 只暴露有限操作；Linux 使用 Unix peer UID 校验。HTTP 服务使用 netgo 普通用户，只有 helper 管理 TUN、nftables 与策略路由。远程文件访问限制在显式交换目录，禁止路径穿越和符号链接。

新身份源可实现独立认证适配器，新仓储实现现有接口，新平台实现 TunFactory 和 media 的采集与播放模块。新编码格式需同时更新协商、关键帧恢复、移动播放、实际编码统计和回退测试。破坏性变更需同步版本、客户端、生成契约和发布说明。

桌面登录启动由独立 `runtime/startup` 适配器管理，普通启动与恢复共享合并为一个当前用户 OS 项。Windows 使用注册表 API，macOS 使用 LaunchAgent，Linux 使用 XDG autostart。写入后读取核对，偏好保存在数据目录 `startup.json`；持久化失败时补偿恢复原 OS 项。关闭登录启动也关闭恢复共享，关闭恢复共享不影响单独开启的普通启动。安装器不启用启动项，卸载器仅移除属于当前安装路径的项。

架构参考 [Zed](https://github.com/zed-industries/zed)、[GPUI Kit](https://github.com/longbridge/gpui-kit)、[RustDesk](https://github.com/rustdesk/rustdesk)、[BoringTun](https://github.com/cloudflare/boringtun)、[GStreamer](https://gstreamer.freedesktop.org/)。参考项目的授权条件独立适用。
