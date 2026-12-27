# Rust 重构与验证记录

当前代码已完成 Go 后端与旧桌面实现的替换：Cargo workspace 包含 domain、store、service、platform、network、core、sdk 和 GPUI desktop。移动界面仍为 Kotlin / Compose 与 SwiftUI，调用 Rust SDK。版本统一为 0.4.0，API 3、SQLite schema 11、远程 wire 4。项目处于开发验收阶段。

删除了 770 个废弃的受版本控制文件，包括 Go 源码、Go 模块与上游补丁、旧 Win32 / GTK / macOS 桌面 UI、被替代的 C++ 网络业务核心、旧工作流、旧脚本与旧方案文档。仍需使用的原生媒体代码已迁到 packages/platform-media/native，SDK 公共头文件集中到 crates/sdk/include。

业务边界包括本地账号与设备认证、原子账号创建、凭据轮换与丢失响应恢复、资源授权、短期租约、WireGuard / TUN、UDP / TLS 中继、远程票据与权限缩减、独立文件任务、诊断、安装、VPS 配对、DDNS 和备份恢复。桌面后台通过带凭证的 IPC 与 GPUI 解耦；Linux HTTP 服务与特权 helper 分离。

GPUI 页面按设备、站点、观看、传输和设置拆分；提供浅深色主题、文件导入、完整连接邀请、剪贴板、共享画质、可信设备期限和明确的状态反馈。失焦、页面切换与窗口失活释放按键；退出等待任务回收。原生移动的 API、Profile 字段、存储回调和 VPN 配置同步更新。

已执行的必要验证：

- Windows Rust 全 workspace 编译检查；release 构建覆盖服务、SDK、后台和 GPUI。
- 11 项定向 Rust 测试：票据向量、原生 Profile 字段与 443 候选、事务回滚 / 重新打开 / 旧 schema 拒绝、提交失败撤权、输入释放、真实 TLS 连接与 327,697 字节文件往返、认证重放和刷新恢复、账号创建幂等、双栈 STUN 和 WireGuard 密钥校验。
- Web 类型检查、Vite 生产构建；管理路由和认证 20 项定向检查。
- Windows 原生媒体库重新编译；GPUI 在隔离桌面启动并检查设备、站点、设置与主题切换。
- 备份恢复与共享 443 VPS 配对 / 导入使用项目内临时配置验证，保留配置与身份密钥。
- Python / JSON 源码检查、零 Go 构建依赖检查与 Git diff 检查。

后续原生构建修复覆盖项目内 Android SDK、Gradle 执行权限、旧移动桥接命名空间、VPN 权限调用上下文、移动 VPN 描述符与桌面 TUN 的隔离、Apple 系统媒体框架链接、Windows SDK 同目录 DLL 提取及 GNU 宿主工具链。C++ 输入适配调用 Rust 提供的休眠感知时钟，避免重复实现。SDK 提取的三项回归检查、Windows workspace 检查与网络定向测试通过。Apple runner 优先使用预装 CMake / Ninja，避免无关的 Homebrew 更新阻塞构建。

| 构建 | 当前结果与记录 |
| --- | --- |
| Windows GNU | [CI 通过](https://github.com/sck03/NetGo/actions/runs/52185034752)，本机重新构建 c968b99，两个 ZIP 的 CRC 与 SHA256SUMS 通过，GPUI 在隔离桌面启动 |
| Linux 客户端、amd64 / arm64 服务端与 VPS | [CI 通过](https://github.com/sck03/NetGo/actions/runs/52185034752) |
| Android arm64，full / remote | [CI 通过](https://github.com/sck03/NetGo/actions/runs/52186465894)，基于 c968b99 |
| macOS arm64 / x86_64 | arm64 首轮通过；[后续构建](https://github.com/sck03/NetGo/actions/runs/52186861937)基于 a7a6c7c，待完成；新包保留 .app 根目录 |
| iOS 真机 / 模拟器 | [首轮](https://github.com/sck03/NetGo/actions/runs/52186865565)真机编译通过，模拟器因 Xcode 默认构建双架构而链接失败；已按 Rust 静态库架构固定 ARCHS，待重跑；关闭签名仅用于编译验证 |

首次构建失败及后续修复不计为通过。52185034752 中已通过的 Windows / Linux 产物保留；该整次运行因旧 Android 失败、Intel 工具更新阻塞及 Apple 单独重跑而未整体成功，按表中各 job 分别确认。

这些验证不代表完整测试矩阵或生产验收。本机未运行 Linux、macOS、Android、iOS 的应用。真实 TUN / nftables / 策略路由、跨公网中继、真实桌面编解码性能、移动系统权限、ACME DNS 提供商与容器部署仍需在对应环境验收。TLS 测试的视频回调为合成传输夹具，不是编解码性能结论。诊断的真实网络验收保持 NOT-RUN。

依赖在本轮核对稳定版本并锁定；TypeScript 6.0.3 因 vue-tsc 和零 Go 工具链保留。rathole 最新稳定版本为 0.5.0。外部下载不关闭 TLS 验证，Windows 原生准备支持使用项目内已验证的官方 Wintun 归档。

清理已执行，包含旧 Go / Caddy / frp 工具与缓存、旧 Windows 程序、旧 Web 输出、临时测试数据库、日志及 Rust 编译中间文件。保留最新 Windows 包、当前 Node / 原生头文件 / FXC / Wintun 和审计清单。原会话记录的逻辑体积为 11,505,991,984 字节，清理后约 196 MB，减少约 98.3%。这些是目录文件长度合计，不是文件系统分配空间。记录留在 `.cache/cleanup/rust-rewrite`，Git 历史不重写；本地与远端只保留 main。
