# Rust 重构与验证记录

当前后端为 Rust。Cargo workspace 包含 domain、store、service、platform、network、core、sdk 和 GPUI desktop。移动界面使用 Kotlin / Compose 与 SwiftUI，通过 Rust SDK 接入。版本为 0.4.0，API 3、SQLite schema 11、远程 wire 4。项目处于开发验收阶段。

## 连接、网关与多端界面优化

本轮以 [1b9282f](https://github.com/sck03/NetGo/commit/1b9282fe272bbb2f2e7126a48043f2ab59b16178) 为基线，沿用 Rust 后端和原生平台适配层。

- 拆分客户端续租和中继读写模块。修复会话失效后自动重新申请、部分帧中断后错位，以及初始化失败时未释放租约的问题。
- 将设备、对端和会话筛选移到 SQLite。合并普通续租触发的策略更新，补充 helper 实际运行状态检测，修正 Web 设备和会话计数。
- 管理台拆出概览组件并核对路由契约。桌面和移动端统一导入确认、主机可用性、授权提示和连接状态。桌面复用待显示帧缓冲区，移动桥接按实际返回长度复制结果。
- 分开代理流量、单帧、控制请求和导入配置的上限，规则与上游参考见 [AGENTS.md](../AGENTS.md)。

Windows 本地定向验证通过了 18 项 Rust 库测试、87 项 Web 测试、Web 类型检查与生产构建、Rust 格式和源码检查，以及桌面、SDK 和服务端的 Cargo 编译检查。未运行完整测试矩阵、移动端原生构建、跨平台实机或公网吞吐测试。下文的构建产物、性能数字和 CI 结果均为历史记录。

本次工作区清理移除了 11 项可重建产物，共 5,143,302,326 个逻辑字节。包括旧 Windows 客户端与 ZIP、测试工作副本和测试数据库、Web 构建目录、依赖缓存和 Rust 编译产物。清理后逐项核对无残留文件。保留开发工具和本地审计记录，未改写 Git 历史。

## 历史记录 · 九阶段改造

该阶段从已完成后端替换的 `73e9bce` 继续。主要改动见 [b532600](https://github.com/sck03/NetGo/commit/b5326002bc4bac1e94ae0a9e955b81853cb7978e) 和 [9f14c9b](https://github.com/sck03/NetGo/commit/9f14c9b96383fd6702645d1e1c34541430d33ec8)。[cf5cb86](https://github.com/sck03/NetGo/commit/cf5cb86b5af1537ea6eaa2a0d1ba4fc414cfdc59) 修正 Android 测试任务，当时的本机 Windows 包使用该提交。[cde56a9](https://github.com/sck03/NetGo/commit/cde56a99f6f0eaff1bcf8b28bf10bb76dc3b7b46) 修复 iOS 静态链接并更新 Apple 构建检查。[b7764d4](https://github.com/sck03/NetGo/commit/b7764d441b095521fa45a76d83d6dd6c98ca6434) 删除旧 Swift 桌面专用的 IPC 和构建依赖。

| 阶段 | 本轮改动 |
| --- | --- |
| 1 授权与功能 | 直连和站点都按本机选择缩减权限。续约不能恢复已拒绝权限。分离可信设备、登录后恢复直连和站点免确认。补齐恢复登录、替换会话与站点信任确认 |
| 2 数据与事件 | Rust 统一主机摘要、连接状态、能力与并发限制。各端共享契约样本，文件进度按任务合并，剪贴板与输入回执独立消费 |
| 3 会话与媒体 | 拆分文件任务和续约监控，限制队列，回收后台任务。视频按数据就绪提交，复用 Windows 媒体资源，只向界面交接最新帧 |
| 4 品牌与组件 | 桌面明暗主题、图标导航、主按钮和焦点样式。接入 Windows ICO、Linux SVG、macOS ICNS、Android 自适应图标、iOS AppIcon 和 Web 站点图标 |
| 5 GPUI 桌面 | 拆分工作区导航、直连与共享、站点、观看和传输。默认仅观看，折叠额外权限，自动选址，显示视频统计。Windows 桌面与后台使用 GUI 子系统 |
| 6 移动与 Web | Android 自适应导航与远控布局，iOS 标签页和独立导航，管理台侧栏与明暗主题。对齐 VPN 状态、流量单位、主机授权与会话关闭响应 |
| 7 存储与调度 | SQLite 按条件分页和索引查询。按地址查找网络对端，限制并发 TLS 握手和超时，支持 SIGTERM，减少事务内系统采样 |
| 8 精简与清理 | 移除重复的旧桌面代码、无消费者的内部包装、占位诊断和旧异步删除断言。保留事务失败和刷新失败的回归检查 |
| 9 打包与验证 | 完整、独立桌面包分发。验证平台资源、构建、序列化契约和 Windows 启动、退出、空闲占用 |

### 验证记录

| 构建和产物 | 结果 |
| --- | --- |
| [全平台构建 cde56a9](https://github.com/sck03/NetGo/actions/runs/52257363992) | 9 项任务全部通过。包括共用检查、Windows、Linux 客户端、amd64 与 arm64 服务端及 VPS、macOS 两种架构、Android 和 iOS |
| [精简 Apple 桥接层后的构建 b7764d4](https://github.com/sck03/NetGo/actions/runs/52259236517) | 本次只改动 iOS，定向运行共用检查和 iOS 构建，两项均通过。其他平台沿用上一行的产物 |

已下载并核对以上构建的产物摘要、ZIP 的 CRC、包内或同级的 SHA256SUMS 和源提交。额外检查了桌面两版的入口和图标、Linux 服务端与 VPS 的架构、两版 Android APK 的 JNI 和自适应图标。iOS 真机和模拟器包的主应用及 VPN 扩展均为 arm64，包含 Rust 代码，Mach-O 动态依赖中已无构建机路径。Android、iOS 包没有发行签名。

- 本机通过 Rust 格式检查、工作区所有目标编译检查、16 项定向 Rust 库测试、6 项 Python 构建检查、零 Go 边界检查、Web 类型检查与生产构建、86 项 Web 测试。Clippy 无错误，仍有风格、复杂度与 FFI 安全说明警告。
- [首轮](https://github.com/sck03/NetGo/actions/runs/52246469453)定位到 Compose 嵌套作用域问题。[第二轮](https://github.com/sck03/NetGo/actions/runs/52249986956)完成 Android 两版 Release 编译，但 Gradle 没有注册指定的 Release 单测任务。现使用 `:app:test`，并检查完整客户端的主机契约报告包含测试用例。
- [第三轮](https://github.com/sck03/NetGo/actions/runs/52251681961)通过 Android full 和 remote 的 Release 编译、两版 Debug 单测、Rust 与 Web 检查、Windows、Linux 客户端、两种架构的 Linux 服务端与 VPS、macOS arm64 构建。Android APK 未签名。macOS x86_64 因机器容量不足被取消，重试仍未分配到机器，已将该架构切换到 Intel 机器。
- 第三轮 iOS 虽通过编译，但主程序和 VPN 扩展依赖构建机路径下的 `libnetgo_sdk.dylib`，该批包不可分发。现改用静态归档，并在压缩前检查两个可执行文件的依赖。

### Windows 启动与空闲采样

Windows 本机使用隔离桌面和临时数据目录，以 `--smoke` 启动，绕开系统凭据与登录启动项写入。检查了两个程序的图标和导航、明暗主题、共享入口和退出行为，未观察到额外控制台。两个 ZIP 的 CRC、SHA256SUMS、源提交、文件内容、GUI 子系统和桌面入口图标均已核对。

| 本机包 | ZIP 字节数 | 到首次检测到窗口句柄 | 空闲采样结束时工作集 | 退出方式及退出码 |
| --- | ---: | ---: | ---: | --- |
| NetGo | 10,226,964 | 576 ms | 38.97 MiB | Alt+F4，0 |
| NetGo Remote | 7,600,230 | 384 ms | 38.19 MiB | 侧栏退出，0 |

两次空闲采样各约 12 秒，进程 CPU 计时器均未记录到增量。启动时间为单次观察值，窗口出现不代表网络和媒体已就绪。实测使用 `9f14c9b` 生成的程序，之后仅修改 CI 测试入口并以 `cf5cb86` 重新打包。

### 尚未实测的范围

本轮仅做必要检查。直连 TLS 回环测试使用合成媒体。以下项目仍需目标环境和真实设备，未计入已通过项。

| 场景 | 验收观察点 |
| --- | --- |
| 多平台运行 | Linux 和 macOS 启动与系统权限，Android 和 iOS 签名安装、VPN 授权、断网和休眠后恢复 |
| 两台设备远控 | 直连与公网中继分别测试，核对仅观看、授权缩减、撤销、断线提示和按键释放 |
| 画面与资源 | 固定分辨率和画质，分别记录 30 / 60 FPS 档位的实际显示帧率、往返延迟、码率、CPU、显存与工作集 |
| 会话稳定性 | 连续 100 次连接断开，观察空闲后的线程、句柄和内存走势。24 小时运行中记录异常退出和重连恢复 |
| 部署 | 实际 TUN、nftables、DNS 签发、容器运行与备份恢复 |

### 九阶段改造后的工作区清理

两批清理前均已检查目录、Git 归属、链接和占用情况，预览后再执行删除。审计清单保存在本地，忽略目录不进入 Git。

| 本地审计目录 | 内容 | 删除文件的逻辑字节数 |
| --- | --- | ---: |
| `.cache/cleanup/nine-stages-build` | 编译中间文件、下载缓存、前端依赖和旧构建输出 | 9,683,779,525 |
| `.cache/cleanup/nine-stages` | 35 个测试数据库、合成传输数据、旧日志、测试工作副本和验证用的安装包副本 | 264,387,652 |

合计 9,948,167,177 字节。清理后工作区约 194 MB，当时包含 Git 历史、开发工具、Windows 两版程序和 ZIP。未删除业务库或用户配置，也未重写 Git 历史。删除构建缓存后，下一次完整构建会重新下载并编译依赖。

## 早期 Rust 迁移记录

下列数字和构建链接对应此前的迁移批次，与上方本轮验证分开统计。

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

| 构建 | 历史结果与记录 |
| --- | --- |
| Windows GNU | [CI 通过](https://github.com/sck03/NetGo/actions/runs/52185034752)，本机重新构建 c968b99，两个 ZIP 的 CRC 与 SHA256SUMS 通过，GPUI 在隔离桌面启动 |
| Linux 客户端、amd64 / arm64 服务端与 VPS | [CI 通过](https://github.com/sck03/NetGo/actions/runs/52185034752) |
| Android arm64，full / remote | [CI 通过](https://github.com/sck03/NetGo/actions/runs/52186465894)，基于 c968b99 |
| macOS arm64 / x86_64 | [arm64 构建](https://github.com/sck03/NetGo/actions/runs/52187764068)基于 57cabe5，两个 .app 包的结构、可执行文件架构、CRC 与包内校验和通过。[x86_64 后续构建通过](https://github.com/sck03/NetGo/actions/runs/52194580735) |
| iOS 真机 / 模拟器 | [CI 通过](https://github.com/sck03/NetGo/actions/runs/52189836762)，基于 19ae626；两个 .app 包的结构、arm64 架构、CRC 与 SHA256SUMS 通过；关闭签名，仅进行编译验证 |

首次构建失败及后续修复不计为通过。52185034752 中已通过的 Windows / Linux 产物保留；该整次运行因旧 Android 失败、Intel 工具更新阻塞及 Apple 单独重跑而未整体成功，按表中各 job 分别确认。

iOS 模拟器曾因 Xcode 默认尝试 x86_64 / arm64 双架构、Rust 库仅有 arm64 而链接失败，已固定 ARCHS 与 ONLY_ACTIVE_ARCH。后续 ARM runner 因 GitHub 容量限制未获得机器，改用 Intel macOS 交叉编译相同 arm64 目标后通过；该验证不包含运行 arm64 模拟器。

依赖按迁移时核对的稳定版本锁定。TypeScript 6.0.3 因 vue-tsc 和零 Go 工具链保留。rathole 固定为 0.5.0。外部下载不关闭 TLS 验证，Windows 原生准备支持使用项目内已验证的官方 Wintun 归档。

清理已执行，包含旧 Go / Caddy / frp 工具与缓存、旧 Windows 程序、旧 Web 输出、临时测试数据库、日志及 Rust 编译中间文件。保留最新 Windows 包、当前 Node / 原生头文件 / FXC / Wintun 和审计清单。原会话记录的逻辑体积为 11,505,991,984 字节，清理后约 196 MB，减少约 98.3%。这些是目录文件长度合计，不是文件系统分配空间。记录留在 `.cache/cleanup/rust-rewrite`，Git 历史不重写；本地与远端只保留 main。
