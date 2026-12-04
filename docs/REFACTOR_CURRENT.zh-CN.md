# 本轮重构与验证

更新于 2026-12-04。以当前源码、定向检查和对应提交的 CI 结果为准；旧审查记录不能代替当前平台验收。未部署到生产，因此不增加旧 NetGo API/数据库迁移层。

## 架构与行为

| 模块 | 当前实现 |
| --- | --- |
| Linux 生命周期 | `HostSession` 独立拥有共享线程、取消标志和 host 句柄，`host_worker.cpp` 隔离平台无关的启动/停止逻辑，`host_session.cpp` 适配 GTK、门户和媒体。观看保留独立状态。启动观看失败、结束观看均不暂停共享；停止本机共享也不结束观看。关闭窗口隐藏时停止不可见的观看，保留共享；退出应用先停止并回收共享，再释放 GTK/curl。 |
| 用户界面 | 沿用简洁界面与原有组件。Linux 区分“结束观看”“停止本机共享”，共享状态独立显示。各原生端显示已登录用户桌面范围与配额提示；网页保持卡片、独立编辑草稿和按需展开。 |
| 授权契约 | `remote_access_disabled`（403）、`remote_session_limit`（409）、`remote_capacity_exceeded`（503）分别表示禁用、额度耗尽与服务容量；容量响应带 Retry-After。`connect_error` 仅作原生列表提示，Acquire 始终在事务内实时校验，幂等和撤权约束不变。配额覆盖其他分页/主机上的当前账号会话。 |
| 服务依赖 | API 依赖 peer lookup/request 小接口，不直接绑定具体 NetBird management 类型。账号、设备、远控与网络引擎继续维持各自职责。 |
| 数据库 | 撤销 VPN 租约仅加载完整活动网关/远控依赖及调用者身份，避免克隆无关资源和离线账号。网关提交仍在事务门禁内，WAL/FULL、nonce 持久化和撤权原子性保持。 |
| 媒体 | 桌面端统一初始 20 fps 与按分辨率计算的 0.8–6 Mbps 码率；1280×720 约 3.072 Mbps。发送队列让输入、输入反馈、续租、ping、关闭优先于尚未发送的媒体/文件，保持媒体顺序、当前 OpenSSL 重试对象及有界缓冲。仍为单 TCP/TLS 通道，不等于独立 QoS 或网络自适应。 |
| Linux server CI | 权限测试使用短的项目临时目录，不再把完整测试名称拼进 Unix socket 路径。保留 root 和目录权限检查。 |
| Android CI | Compose 解析直接指向锁定 implementation；昂贵原生编译前执行 Gradle 配置预检，保留 stacktrace/info 与配置/构建日志。只有明确的临时下载错误最多尝试三次；配置或源码错误立即失败。配置失败也有日志产物。 |
| 原生依赖缓存 | Android/Apple OpenSSL 使用源码提交、架构、SDK/NDK、编译器、部署目标、选项及产物哈希的构建回执。缺失、损坏或输入变化时重建，不再只检查库文件存在。 |
| Android 文件选择 | 移除 LocalContext 到 MainActivity 的强转；由宿主注入 DocumentPicker 接口管理选择器生命周期，远控/下载界面不依赖具体 Activity。保留 lint 检查。 |

Windows 原有用户代理监督、凭据安全存储、后台共享恢复、受限 IPC 和关闭窗口保留共享行为继续保留。共享 remote-core / remote-ticket / remote-transport / remote-client 分层不变；没有新加第三方运行依赖。

## 必要验证

本轮只执行与修改相关的检查，不重复全量测试和实机矩阵：

- Go：remote、api、store、contracts、session 包通过；额外覆盖跨主机配额、过期恢复、领域错误 HTTP 状态以及生成 TS 类型。
- 前端：错误提示与远控契约 7 项通过，Vue 类型检查和网页生产构建通过。
- 原生：Windows NetGo 编译通过；真实 TLS 排队优先级/媒体顺序与主机清单检查通过；Linux 平台无关共享生命周期在 Windows 上通过拒绝重复启动、独立停止、重启及回收测试。
- 工具：缓存指纹/损坏产物，以及 Gradle 永久错误不重试、临时错误有界重试共 3 项通过；构建/发布工具契约 12 项通过。
- 本机短基准：100 次同等空回调事务，AccessMutation 约 906,569 B/次、9,252 次分配；LeaseRevocation 约 29,706 B/次、387 次分配。此结果反映载入范围差异，不代表生产吞吐量或完整撤销 API 加速比。

2026-12-04 已核对本轮七个平台的 GitHub Actions 构建/打包结果。首次 Android 构建因 `ContextCastToActivity` lint 失败，注入 `DocumentPicker` 接口后重新构建通过；保留 lint 检查。各平台对应的源码提交和运行记录如下：

| 平台 | 已通过的源码提交 | Actions run |
| --- | --- | --- |
| Windows | `5217b7e` | [47269793760](https://github.com/sck03/NetGo/actions/runs/47269793760) |
| Linux desktop | `b8c6db2` | [47271111853](https://github.com/sck03/NetGo/actions/runs/47271111853) |
| Android | `b8c6db2` | [47271111820](https://github.com/sck03/NetGo/actions/runs/47271111820) |
| macOS | `5217b7e` | [47269793971](https://github.com/sck03/NetGo/actions/runs/47269793971) |
| iOS | `5217b7e` | [47269793941](https://github.com/sck03/NetGo/actions/runs/47269793941) |
| Linux server | `5217b7e` | [47269793934](https://github.com/sck03/NetGo/actions/runs/47269793934) |
| VPS | `5217b7e` | [47269793811](https://github.com/sck03/NetGo/actions/runs/47269793811) |

`b8c6db2` 只修改 Android、Linux 桌面及本页文档；其他平台对应的源码保持在已通过构建的版本。最后补充验证和清理记录的提交仅修改文档，按现有工作流路径过滤不会重跑构建。真实桌面、GPU、设备互控、重启/睡眠恢复和长时间会话未完整验收。

## 支持边界

Windows、macOS、Linux 可作为主机；Android/iOS 是控制端，网页是管理端。当前无人值守要求已登录的图形用户会话、有效 VPN/设备身份与站点授权。Windows 登录前/锁屏/UAC 安全桌面、无图形会话 Linux、移动端系统级被控没有实现。macOS/Wayland 系统权限不能被应用绕过。同一主机只允许一个活动远控会话；Linux/macOS 主机不登记音频能力。

完整登录前被控应另行实现受限系统 supervisor 与每会话 capture/input worker，并验收会话切换与凭据边界；不能靠管理员运行 GUI 宣称具备此能力。动态网络码率/分辨率、多显示器切换、独立文件传输通道仍属后续能力。

## 代码与磁盘清理

移除了 Linux UI 内嵌的共享执行路径和主机/观看共用状态。没有按“Web 无按钮”删除原生端或后台仍在使用的接口；没有删除平台权限适配。过时的本轮报告已更新，不保留已经失效的体积数字。

磁盘主要由项目内工具缓存、依赖和测试构建占用。按清理前审查清单与整理后逐文件统计：

| 项目 | 本次结果 |
| --- | --- |
| 已删除的可再生成缓存 | 638,478,348 逻辑字节，约 608.9 MiB；主要为 Go 编译缓存和部分模块缓存 |
| 剩余审查产物 | 703,277,475 逻辑字节，约 670.7 MiB；已集中隔离 |
| 隔离产物压缩后文件存储大小 | 394,131,814 字节，约 375.9 MiB |
| NTFS 压缩减少的文件存储大小 | 309,145,661 字节，约 294.8 MiB |
| 整理后整个工作区 | 约 1.193 GiB 逻辑大小；Windows 报告的文件存储大小约 786.4 MiB，包含源码、Git、工具及隔离产物 |

文件存储大小按 `GetCompressedFileSizeW` 汇总，不含目录和 NTFS 元数据；不是整盘空闲空间变化。删除的逻辑字节与压缩减少的存储字节分别列出。后续工具运行会重新生成缓存。

本机隔离目录为 `E:\NetGo\.cache\manual-cleanup\20261204-refactor`，其中 `reviewed-targets.json` 保存审查清单、`moved-targets.json` 保存移动记录、`result.json` 保存统计。继续删除隔离目录内残留缓存的命令被自动批准审查拒绝，返回 `blocked by policy`；剩余文件仅移动和压缩，最终删除留给用户。原 `node_modules` 和前轮测试构建已移入该目录，后续前端开发可重新运行 `npm ci`，Go 构建会重新下载模块和生成缓存。

未发现实际部署数据库；扫描到的数据库为依赖测试样本，随对应依赖一起整理。当前源码、嵌入式网页、必要工具、许可证以及本轮少量验证日志保留。本轮日志位于 `.cache/tests/refactor-20261204/`，不提交至 Git。
