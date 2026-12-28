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

`domain` 定义业务模型，`store` 实现 Repository / UnitOfWork。业务写入在事务内完成，失败回滚。网络策略提交失败会撤销 helper 策略。SQL 元数据提供索引和外键，业务记录用强类型序列化。旧 schema 直接拒绝，不迁移、不改写旧数据库。

[查询模块](../crates/store/src/query.rs)集中维护主机、授权、当前会话、历史记录与过期对象的 SQL。每页展示 50 条的查询多取一条，用第 51 条判断是否还有下一页。历史按创建时间和 ID 排序，过期清理分批读取。管理台当页的活动会话仅覆盖该页主机，用户并发配额按整个用户计算。主机指标采样与业务事务分开。

设备、凭据和会话按账号或设备 ID 查询。网络对端通过有效租约关联，避免每次心跳加载整张设备表。过期清理会同时回收失效凭据及无凭据的管理台临时设备。管理台登录不占终端配额。

只延长租期时，服务端与租约一起保存待同步标记，在每 5 秒运行的清理任务中合并下发。授权改变、有效期缩短和撤销同步处理。网关健康需同时满足策略版本一致、helper 已应用策略、网络任务仍在运行。helper 重启后由清理任务重新同步。

Axum 监听器最多同时执行 64 次 TLS 握手，每次限时 5 秒。控制服务在 Unix 上响应 SIGTERM 和中断信号。网络数据路径按地址查找对端，配置变化时同步更新索引。

## 跨端契约

[HostSummary 和 HostStatus](../crates/domain/src/inventory.rs)定义主机列表。普通用户的 `capabilities` 为主机能力与有效授权的交集，管理台显示主机本身的能力。`status` 区分 disabled、offline、vpn_disconnected、busy 和 ready，`desktop_scope` 使用 logged_in_user。用户端还需检查 `connect_error` 和观看权限。站点切换后丢弃旧请求结果，同 ID 更新覆盖前一条，撤销观看权限的主机从列表移除。

服务端测试将 Rust 序列化的主机与[共享样本](../tests/contracts/remote-inventory.json)逐项比较。Web、Kotlin、Swift 和 Rust 消费同一份样本。修改字段或状态时同步更新解析器、[状态文案](../assets/i18n/remote-status.json)和契约测试。

[管理台接口检查](../scripts/check-rust.py)核对 Web 请求清单与 Rust 路由。站点列表只返回 ID、名称、来源和 CA 摘要。iOS 主应用使用 SDK 的 `ng_profile_validate` 离线校验配置，私有存储保留完整 JSON。隧道扩展按导入标识处理新配置，连接时继续执行 Rust 的版本与信任检查。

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

客户端只有一个连接所有者，使用 generation、停止信号和任务回收控制重连。控制服务的 TLS 身份固定为站点 Origin，候选地址只负责拨号。网络权限与租约有期限；路由排除外层控制地址，资源或 DNS 变更重新配置 TUN。桌面通过带凭证的 IPC 调用后台网络服务，GPUI 不以管理员身份运行。

[连接维护模块](../crates/core/src/client/maintenance.rs)在建立连接 5 秒后开始续租，错过的周期直接跳过。先按需刷新凭据，再上报端点、续租并核对租约标识和代次。短时断网可在租约有效期内恢复。撤销或替换后要求显式重连。仅修改资源显示名无需重建 TUN。启动失败和正常断开共用网络停止及租约释放流程。

直连和站点会话都执行共享方实际批准的权限，续约只能缩减。站点票据绑定会话、主机启动标识、密钥和序列。输入有期限、确认和失焦释放。登录后恢复直连共享、直连可信设备和站点免确认分别处理。

远控引擎将[传输任务](../crates/core/src/remote/engine/transfers.rs)与[续约监控](../crates/core/src/remote/engine/monitor.rs)从媒体循环拆出。续约结果通道容量为 1，无变化的成功心跳不入队。停止时唤醒并回收线程，原生回调上下文必须保留到 Rust shutdown 成功。视频有数据即提交解码，解码器繁忙时再按定时器重试。桌面只保留最新待显示帧，按传输 ID 合并进度，独立消费剪贴板和输入回执。

桌面 `runtime` 隔离平台服务、媒体装载和回调。GPUI 负责页面状态和交互。关闭窗口和「退出程序」都会停止并等待观看和共享任务。需要继续共享时请最小化窗口。

服务端网络 helper 只暴露有限操作；Linux 使用 Unix peer UID 校验。HTTP 服务使用 netgo 普通用户，只有 helper 管理 TUN、nftables 与策略路由。远程文件访问限制在显式交换目录，禁止路径穿越和符号链接。

扩展建议：新增身份源实现独立认证适配器；新增仓储实现现有接口；新增平台实现 TunFactory 和媒体 C ABI；新增中继实现独立传输模块。保持 API、SDK ABI、媒体 ABI 分别版本化，新增破坏性协议必须同时更新原生客户端和契约。

参考：[Zed](https://github.com/zed-industries/zed)、[GPUI Component](https://github.com/longbridge/gpui-component)、[RustDesk](https://github.com/rustdesk/rustdesk)、[BoringTun](https://github.com/cloudflare/boringtun)、[rathole](https://github.com/rathole-org/rathole)。参考项目的授权条件独立适用。
