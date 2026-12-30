# NetGo 0.5.0 重构与验证记录

## macOS arm64 构建调整

本次后续增量基于 [d9eb7f4](https://github.com/sck03/NetGo/commit/d9eb7f4eccc987743b3f920c0d94818e013b8ba9)。macOS 桌面完整版和独立版仅支持 Apple Silicon（arm64），最低系统版本仍为 macOS 14。架构约束集中在共享构建配置；打包固定使用 `aarch64-apple-darwin`，桌面和网络代理的二进制入口也明确拒绝其他 macOS 架构。共享领域、网络和系统适配模块不增加处理器分支。

CI 移除 Intel 构建矩阵和架构选择输入，改用原生 arm64 `macos-26`，产物名称固定为 `macos-arm64`。arm64 构建不再安装 x86 汇编器 NASM。iOS 的独立交叉构建宿主、Android NDK 的宿主目录名称和旧发行包清理规则保留各自职责，不代表仍发布 Intel macOS 客户端。支持矩阵、构建说明、README 和 `AGENTS.md` 已同步。

必要验证：构建资源测试 **9 项通过**（包含显式参数和环境变量拒绝 Intel / Universal 架构），完整与独立版 arm64 构建计划、Intel 命令行拒绝、工作流 YAML 与 arm64 配置、Rust 格式及源码契约检查通过。本次不运行完整测试；Windows 本机没有 Xcode / macOS SDK，实际 arm64 编译和打包以对应提交的 GitHub CI 结果为准。

本次清理已删除测试临时目录；没有重新生成大体积编译或依赖缓存，也没有发现废弃数据库或 macOS Intel 安装包。检查期间发现正在运行的 Windows 远控客户端及配套发行文件，予以保留；其他构建进程活动期间也保留共享临时工具目录。审计位于本机 `.cache/cleanup/macos-arm64/`。下文的 6.21 GiB 为上一轮清理量，不重复计入本次。

## Rust 与远控重构记录

本轮增量基于 [aa0cebe](https://github.com/sck03/NetGo/commit/aa0cebe05d920b3a094a39e2efd2af3600dbee71)，保持站点 API **4**、SQLite schema **13**，远控协议升级为 **9**。服务端与共享业务逻辑采用 Rust，继续保留系统 UI、VPN、媒体、输入和文件提供器的原生适配。不保留旧远控协议兼容路径，服务、helper、中继和客户端应从同一提交构建。首次部署使用全新数据目录，见[运维说明](OPERATIONS.zh-CN.md)。

## 模块边界

| 模块 | 职责与扩展方式 |
| --- | --- |
| domain / store | Rust DTO、权限、校验与协议；Repository / UnitOfWork 隔离 SQLite |
| service | Axum API、账号、会话与部署；特权网关变更由独立 helper 执行 |
| platform / network | 系统文件、子进程、TUN、WireGuard、路由和中继；通过平台接口隔离实现 |
| core | 安全 Rust 客户端操作、远控状态机、恢复预算、权限、输入和传输生命周期 |
| sdk | JNI / C ABI、外部表示转换、回调和句柄所有权；不另建业务状态机 |
| media / apps | 系统媒体与输入适配，GPUI / Compose / SwiftUI 界面及 Vue 管理台 |

桌面 Rust 调用直接使用安全接口。各端复用 domain 契约，展示偏好可以由界面包装；不为统一语言而重写系统界面或绕过系统权限。三张独立的平台主控、被控和网络构建能力表见[架构说明](ARCHITECTURE.zh-CN.md)。`AGENTS.md` 和[构建说明](BUILD_CLIENTS.zh-CN.md)同时记录桌面、移动、Web、站点与 VPS 的功能差异。

## 修复与优化

- **helper 服务账号**：运行、安装、恢复及卸载统一解析 `netgo` 服务账号 UID，不再把通常由 root 拥有的配置文件属主当成服务用户；自定义 `--allow-uid` 仍显式生效。继续校验控制 socket 的所有者、文件类型及活动监听器。
- **网络清理**：先分配并接管 TUN，再配置路由与 DNS；首次配置或后续清理失败均保留设备和待处理项。清理聚合失败，只重试未完成的操作；后续断开或连接先处理该待办。SDK 请求被取消也不会取消已开始的收尾。界面用 `engine_cleanup_failed` 明确提示并提供「重试清理」，避免误报系统网络已恢复。
- **远控解码**：每种编码在同一会话最多重建一次解码器，预算不随画质变化或成功帧刷新；AV1 再失败时显式请求一次 H.264 回退，等待新格式最多 5 秒。新格式通过视频 FIFO 发送，旧格式分片不得跨越切换边界。运行中尺寸 / 帧率初始化失败复用相同恢复逻辑；并发手动画质调整失败仍回报原因。
- **媒体与撤权**：桌面音频具有独立队列与所有者，撤销音频权限时释放排队声音和设备，保留视频。Android 解码错误交给 Rust 统一恢复。Apple 校验实际格式参数，并在首个真实码流样本上探测 VideoToolbox 解码输出；AV1 要求硬件路径。探针不能证明实时吞吐、功耗或温度表现达标。
- **桌面响应**：偏好与收藏各用一个最新快照槽位，经单个后台写入者合并保存，失败保留数据并允许重试；显式退出等待保存，失败保留应用。设置页面读取缓存快照，将系统启动状态探测和持久化移出渲染路径，并串行处理设备设置操作。
- **UU 远程交互参考**：桌面保留设备列表 / 详情与独立观看窗口，突出连接操作，按需展开权限与设备信息，已有会话可以直接返回；观看控制中心随内容和窗口高度收缩。移动端以画面为主，隐藏常用工具后收为紧凑恢复入口；旋转或视口变化先释放输入，再更新坐标。保留 NetGo 标识、平台原生框架及可访问性要求。详细规则见[前端设计规范](DESIGN.zh-CN.md)。

远控协议常量、Android / Apple / Web 生成契约、错误文案及运维要求一同更新。本轮精简的是同步磁盘 / 系统探测路径和原生端重复的失败处置，不把平台适配器、生命周期守卫或 FFI 导出误当成无效代码。

## 必要验证

本轮仅执行受影响路径的编译、契约和定向回归，没有执行完整跨平台回归或长时间负载测试。

| 检查 | 本轮结果 |
| --- | --- |
| Windows Rust 编译 | `netgo-desktop`、`netgo-sdk`、`netgo-service` 的 `cargo check --locked --all-targets` 通过；最后补修后增量复查通过 |
| Rust 定向回归 | 30 项通过：网络回滚 4、连接与清理 10、播放恢复 3、媒体队列 4、桌面保存 2、SDK 远控 7 |
| Web | Vue 类型检查和 Vite 构建通过；前端测试 96 项通过 |
| 构建脚本 | Python 测试 19 项通过 |
| 共享契约 | 34 个 Rust DTO、146 条共享文案一致；管理 API 路由、JNI 签名、C ABI 编译断言及 zero-Go 检查通过 |
| 原生头文件 | 7 个公开头文件分别通过 C11 与 C++20 独立语法编译；不等同于全平台 ABI 验证 |
| 收尾 | `cargo fmt --all -- --check`、`git diff --check` 通过 |

连接清理回归包含 SDK 等待被取消后保留任务、首次退出失败的错误上报，以及已有失败任务在同次重试请求中真正执行一次清理。

没有执行 CPU、RSS、帧时间、输入延迟或移动功耗基准，不提供性能提升百分比，也不宣称已达到 UU 的操控手感。Windows 编译不能代替实际窗口、采集、播放和输入测试；本机没有 Android SDK、Swift / Xcode / Apple SDK 或 Linux / WSL / Docker，移动端原生编译、真机与 Linux 内核集成仍需在目标环境执行。发布前应验证权限撤销、旋转 / IME、外设、多屏 / DPI、休眠恢复、文件提供器、弱网及网络切换。

## 工作区清理

必要验证完成后，已按 `clean-workspace.ps1` 的预览审查和进程检查执行清理，删除以下 5 个生成目录：`.cache/tests`、`.cache/toolchain`、`node_modules`、`apps/ui/dist`、`.tools/node-v26.15.1-win-x64`。实际释放逻辑体积 **6,669,945,037 字节（6.21 GiB）**；清理后、提交前工作区约 **16.03 MiB**，包含源码、Git 历史、保留工具和审计。主要释放的是本轮验证生成的依赖与编译缓存，不能据此推断发行包或运行内存缩小比例。

保留测试源码、`.tools/nasm-3.02`、`.tools/windows-sdk` 及 `.cache/cleanup/` 审计。未发现可确认废弃的业务数据库或旧发行包，没有删除业务数据。后续命令可重建空的项目内临时目录；依赖与编译缓存由下次构建重新生成。

本机审计位于 `.cache/cleanup/remote-optimization/`：`cleanup-plan.json` / `reviewed-scope.json` 记录预览范围，`deletion-log.json` / `cleanup-result.json` 记录实际清理，`validation-summary.json` 和各检查日志记录本轮结果。

上一轮测试及清理量保留在[基线记录](https://github.com/sck03/NetGo/blob/aa0cebe05d920b3a094a39e2efd2af3600dbee71/docs/RUST_REWRITE.zh-CN.md)，不计入本轮结果。复测入口与清理脚本用法见[构建说明](BUILD_CLIENTS.zh-CN.md)，远端验证以[实际 CI 结果](https://github.com/sck03/NetGo/actions/workflows/rust.yml)为准。
