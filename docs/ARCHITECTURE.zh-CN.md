# Rust 架构

采用单仓库 Cargo workspace 和模块化单体服务。业务服务依赖 domain 与仓储接口，SQLite、系统 helper、HTTP、移动 ABI 和 GPUI 都是边界适配器。新增功能优先扩展独立业务模块，避免 UI 直接访问数据库或执行系统命令。

```mermaid
flowchart LR
  D[GPUI 桌面] --> C[core 共享客户端]
  M[Kotlin / Swift 原生移动] --> S[sdk C ABI]
  S --> C
  C --> N[network / platform]
  C --> R[Rust 远程会话引擎]
  R --> A[原生媒体适配]
  C --> H[Axum HTTP]
  W[Vue 管理台] --> H
  H --> B[账号 / 租约 / 资源 / 远程授权]
  B --> Q[Repository / UnitOfWork]
  Q --> DB[SQLite]
  B --> G[本地特权 helper]
  G --> N
```

## 存储与服务

`domain` 定义业务模型，`store` 实现 Repository / UnitOfWork。SQLite 使用 WAL、一个串行写连接和两个轮询分配的读连接。只读事务不能注册提交后任务。业务记录用强类型序列化，SQL 元数据提供索引和外键。只接受当前 schema，旧库需保留在独立目录。

[策略交付](../crates/service/src/sessions.rs)分为两步。事务内生成带修订号的策略快照，提交成功后按提交顺序交给 helper。提交失败不会调用 helper。等待 helper 时已经释放写连接，读取和无关写入可以继续。交付失败时请求清空网关策略，并对刚分配的租约或远控预留执行补偿清理。此时数据库已提交，不能将接口错误当作整笔事务回滚。下一轮对账会检查实际运行状态和策略修订号。

[查询模块](../crates/store/src/query.rs)集中维护主机、授权、当前会话、历史记录与过期对象的 SQL。每页展示 50 条的查询多取一条，用第 51 条判断是否还有下一页。历史按创建时间和 ID 排序，过期清理分批读取。主机指标采样与业务事务分开。

主机清单只附带本页电脑上的会话。管理员通过 `GET /netgo/v3/admin/remote/sessions` 独立查询全站未关闭且未过期的会话。`scope` 可取 `all`（默认）、`active`（已激活）或 `pending`（等待接入或确认）。查询先按状态筛选，再利用每台主机最多一个未关闭会话的约束，以主机 ID 作为 `after` 游标。返回结果批量补全本页的主控账号和主机名称。概览按 `active` 统计，用户并发配额计算该用户在全站的全部活动会话。

站点共享通过 `PUT /netgo/v3/remote/host` 注册。心跳和停止使用注册时的设备 ID 和本次启动标识 `boot`。共享任务退出时先回收心跳线程与监听，再向同一路径发送带 `id` 和 `boot` 的 `DELETE`。服务端仅停用匹配的当前实例，保留主机和授权。重复停用不增加修订号，旧实例的心跳或停止请求不影响新的共享。注册和停用只查询本机的未关闭会话，存在预留时同步回收并在提交后更新网关策略。

设备、凭据和会话按账号或设备 ID 查询。网络对端通过有效租约关联，避免每次心跳加载整张设备表。过期清理会同时回收失效凭据及无凭据的管理台临时设备。管理台登录不占终端配额。

只延长租期时，服务端与租约一起保存待同步标记，在每 5 秒运行的清理任务中合并下发。授权改变、有效期缩短和撤销同步处理。网关健康要求策略版本一致、策略已应用、网络任务运行中且未处于恢复状态。[Linux helper](../crates/service/src/bin/netgo-helper.rs)监督网络任务，异常后清理旧任务和规则，以 1 至 32 秒的退避间隔尝试恢复。恢复后由服务重新下发策略。专用 nftables 表在同一批指令内替换。

Axum 监听器最多同时执行 64 次 TLS 握手，每次限时 5 秒。控制服务在 Unix 上响应 SIGTERM 和中断信号。HTTP 分发、视图构建、远控清单、授权和会话生命周期各自维护。网络层按职责拆分[对端索引](../crates/network/src/peers.rs)、[策略匹配](../crates/network/src/policy.rs)、[路由计算](../crates/network/src/routing.rs)、[任务管理](../crates/network/src/workers.rs)和[可达性](../crates/network/src/health.rs)。数据路径复用已解析的地址及访问规则。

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

## 连接和资源生命周期

客户端只有一个连接所有者，使用 generation、停止信号和任务回收控制重连。取消断开操作不会丢失尚未回收的任务。[连接建立](../crates/core/src/client/bootstrap.rs)在探测前订阅网络变化。所有候选拨号共享站点证书和 TLS 身份，候选地址只负责拨号。切网时使旧连接池和对端路径失效。桌面通过带凭证的 IPC 调用后台网络服务，GPUI 不以管理员身份运行。

[连接维护模块](../crates/core/src/client/maintenance.rs)按 5 秒周期续租，错过的周期直接跳过。续租请求合并端点更新、对端同步与中继票据刷新。端点平时每 60 秒刷新，切网和任务恢复时提前探测。[拓扑标识](../crates/service/src/plan.rs)不包含每轮变化的时间戳，未变化时省略完整拓扑。TUN 按实际路由、地址、访问规则和 DNS 变化重建，显示名变更不触发重建。全隧道排除外层控制和中继地址。

[桌面路由适配器](../crates/network/src/routing/native.rs)在阻塞任务中创建网络设备并应用路由与 DNS。Linux 每次安装前读取一次 IPv4 路由表以检查前缀冲突。配置中途失败时尝试撤销本次 DNS 设置并逆序删除已安装的路由。移动端通过各自的系统 VPN 接口配置网络。

每秒采样网关与各对端的握手、最近收包、路径和延迟。TUN 就绪后进入 `negotiating`，网关可达才进入 `connected`，网关可达但部分对端不可达时为 `degraded`。初次等待超过 15 秒或已连通后失联进入 `recovering`。只有 `connected` 和 `degraded` 可发起新的站点远控。短时断网可在租约有效期内恢复。租约被撤销、替换或已到期时需显式重连。启动失败和正常断开共用网络停止及租约释放流程。

直连和站点会话都执行共享方实际批准的权限，续约只能缩减。站点票据绑定会话、主机启动标识、密钥和序列。连接预留由[生命周期模块](../crates/core/src/remote/engine/lifecycle.rs)管理，拒绝、取消、初始化失败和正常结束都执行释放。共享端保持同一握手任务直到完成或停止，周期计时器不会重新开始握手。输入有期限、确认和失焦释放。登录后恢复直连共享、直连可信设备和站点免确认分别处理。

文件传输使用带元数据的二进制块，一个窗口最多 4 块。上传在窗口末端确认，下载在窗口内并行发出读取请求。取消与数据包走同一有序队列，进度、取消和结果按任务 ID 关联。目录按文件名游标继续读取。控制、音视频与文件数据分开排队，使用有界队列施加背压。

远控引擎将[传输任务](../crates/core/src/remote/engine/transfers.rs)与[续约监控](../crates/core/src/remote/engine/monitor.rs)从媒体循环拆出。续约结果通道容量为 1，无变化的成功心跳不入队。停止时唤醒并回收线程，原生回调上下文必须保留到 Rust shutdown 成功。视频有数据即提交解码，解码器繁忙时再按定时器重试。桌面只保留最新待显示帧，按传输 ID 合并进度，独立消费剪贴板和输入回执。

桌面 `runtime` 隔离平台服务、媒体装载和回调。GPUI 的独立观看窗口管理输入焦点和渲染资源。关闭观看窗口只停止对应的观看任务，关闭主窗口或退出程序会等待观看和共享任务回收。需要继续共享时请最小化主窗口。

服务端网络 helper 只暴露有限操作；Linux 使用 Unix peer UID 校验。HTTP 服务使用 netgo 普通用户，只有 helper 管理 TUN、nftables 与策略路由。远程文件访问限制在显式交换目录，禁止路径穿越和符号链接。

扩展建议：新增身份源实现独立认证适配器；新增仓储实现现有接口；新增平台实现 TunFactory 和媒体 C ABI；新增中继实现独立传输模块。保持 API、SDK ABI、媒体 ABI 分别版本化，新增破坏性协议必须同时更新原生客户端和契约。

参考：[Zed](https://github.com/zed-industries/zed)、[GPUI Component](https://github.com/longbridge/gpui-component)、[RustDesk](https://github.com/rustdesk/rustdesk)、[BoringTun](https://github.com/cloudflare/boringtun)、[rathole](https://github.com/rathole-org/rathole)。参考项目的授权条件独立适用。
