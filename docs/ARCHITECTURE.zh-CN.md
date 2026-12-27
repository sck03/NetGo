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

domain 不依赖系统、数据库或 UI；store 实现 Repository / UnitOfWork。业务写入在事务内完成，失败回滚；网络策略提交失败会撤销 helper 策略。SQL 元数据提供索引和外键，业务记录用强类型序列化。旧 schema 直接拒绝，不迁移、不改写旧数据库。

客户端只有一个连接所有者，使用 generation、停止信号和任务回收控制重连。控制服务的 TLS 身份固定为站点 Origin，候选地址只负责拨号。网络权限与租约有期限；路由排除外层控制地址，资源或 DNS 变更重新配置 TUN。桌面通过带凭证的 IPC 调用后台网络服务，GPUI 不以管理员身份运行。

远程会话包含媒体循环、控制续约监控和文件任务。权限只能缩减，票据绑定会话、主机启动标识、密钥和序列；输入有期限、确认和失焦释放。原生适配器借用回调上下文，其生命周期必须持续到 Rust shutdown 成功。退出应用先停止并等待任务；关闭窗口仅最小化以保持共享。

服务端网络 helper 只暴露有限操作；Linux 使用 Unix peer UID 校验。HTTP 服务使用 netgo 普通用户，只有 helper 管理 TUN、nftables 与策略路由。远程文件访问限制在显式交换目录，禁止路径穿越和符号链接。

扩展建议：新增身份源实现独立认证适配器；新增仓储实现现有接口；新增平台实现 TunFactory 和媒体 C ABI；新增中继实现独立传输模块。保持 API、SDK ABI、媒体 ABI 分别版本化，新增破坏性协议必须同时更新原生客户端和契约。

参考：[Zed](https://github.com/zed-industries/zed)、[GPUI Component](https://github.com/longbridge/gpui-component)、[RustDesk](https://github.com/rustdesk/rustdesk)、[BoringTun](https://github.com/cloudflare/boringtun)、[rathole](https://github.com/rathole-org/rathole)。参考项目的授权条件独立适用。
