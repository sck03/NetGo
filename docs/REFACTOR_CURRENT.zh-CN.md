# NetGo 重构与验证 · 更新至 2026-12-25

## 2026-12-25 六阶段改动及验证边界

| 阶段 | 本轮变更 | 定向验证 |
| --- | --- | --- |
| 1 连接与恢复 | 初连与恢复共用就绪等待。恢复失败保留错误并重试，完成之前不续租。 | Go 客户端与恢复用例 |
| 2 移动网络 | 每次启动独立监听，区分空路由与未就绪，只改动选择差异。应用路由后复核系统网络配置结果。移动端读取中继地址，iOS 标识过期统计。 | 连接状态、路由增量和接口配置失败回归测试，SDK 四处补丁适用性检查 |
| 3 Android 客户端 | 从共享查看器分出站点服务和独立入口，站点按主机选择本次权限。两版使用独立应用 ID。 | Kotlin 主机清单 6 项和传输回归、双版 APK 结构与发布清单的合成样例 |
| 4 Windows 显示 | 最小化时保留最新一帧紧凑 NV12 数据，释放空闲显示缓冲。恢复后由客户端循环呈现静止画面。 | 带行填充的像素往返、缓冲复用和布局测试，运行时 C++ 语法检查 |
| 5 管理台与服务端 | 保留选中主机和未提交的授权草稿，跨主机隔离并复核编辑版本。资源分页只查询必要列，续租复用已有编码长度。 | Go 存储、会话、API 与契约测试，前端 19 项、Vue 类型和 Vite 构建 |
| 6 诊断与交付 | 网络验收采集器导出最小摘要。管理台、诊断导出和 doctor 按相同条件显示结果。 | Go 诊断和 Python 报告测试。详见[接入方法](NETWORK_ACCEPTANCE.zh-CN.md#将实测摘要接入运行诊断) |

本机缺少 Android SDK，Gradle 配置检查在查找 SDK 时停止。没有生成真实 APK，未编译 Apple 客户端，也未做全量测试、跨设备和长稳验收。测试样例不会计入实测结果。本轮没有测量吞吐量、帧率或资源占用改善百分比。

本地清理覆盖根目录旧构建、可重建依赖缓存和本轮 27 个临时测试文件，合计约 1.63 GiB 逻辑大小，包含本轮生成物。复测时重新生成的 Go 缓存已再次清理，未重复计入。保留当前工具链、服务端嵌入的管理台资源和待复核的实测记录。未发现需清理的旧业务数据库。

## 2026-12-25 管理端契约、会话清理与客户端恢复（此前记录）

- 账号编辑从通用服务拆出。管理端和 Go 共用生成的九字段更新模型，服务端在事务内保留身份、认证和清理状态。账号页只读取关联资源名。请求格式、资源错误码和可见页面的刷新间隔见[集成契约](INTEGRATION_CONTRACT.zh-CN.md)。
- 会话清理按到期行和活动会话的依赖读取数据。编辑资源时跳过离线账号，删除时在同一事务清理授权并推进编辑版本。路由匹配按网段建立索引并去重。SQLite 内存库短测中，无到期记录的清理事务每次耗时从 2.742 ms 降至 0.376 ms，范围和复测命令见[性能基线](PERFORMANCE_BASELINE.zh-CN.md)。
- Go 与 Windows 在申请租约时复用同一操作键恢复传输中断。Windows 退出时等待远控线程结束，失焦或结束控制时释放鼠标捕获。Android 分离站点导入组件和远控状态，Linux 与 Android 复用控制器的身份判断，Apple 校验离线导入的身份和端点版本。终态交互见[远控界面](REMOTE_UI.zh-CN.md)。

### 本轮验证和本地清理

本轮复测 `internal/accounts`、`internal/api`、`internal/client`、`internal/session`、`internal/store`、`internal/site`、`internal/remote`、`internal/devices` 和 `internal/engine/netbird`，均通过。前端 85 项测试、Vue 类型检查和生产构建通过。此前 Windows 增量构建与 4 项原生测试通过，本轮未重跑完整平台矩阵。未运行全量回归、跨设备或长稳测试，未编译 Android、Apple 和 Linux 客户端。

旧发行包、测试构建、日志和上游依赖副本先经过清单与源码校验，再删除归档中的 35,560 个文件，共 1,716,040,586 字节。Go 编译与模块缓存另清理 3,787,032,072 字节。合计清出 5,503,071,906 逻辑字节，约 5.12 GiB；审计副本保存在 `.cache/cleanup/20261225-refactor-closeout/`。清理前数据库清单的 28 条路径记录均对应 NetBird 或 modernc SQLite 依赖测试样本，含重复副本，没有业务数据库。随后清除一次性原生构建、两份验证输出、已核验的上游源码副本及语言缓存，共 5,842 个文件、449,520,789 字节（约 428.6 MiB）。当前 `dist`、`.tools`、验收采样记录和未完成矩阵的测试夹具均保留。本轮重建了内嵌管理端，未重新打包客户端。

## 2026-12-25 Windows 远控画面、全屏和设备授权（此前记录）

Windows 独立直连和完整版共用[原生远控窗口](REMOTE_UI.zh-CN.md)。新帧到达前保留上一帧，背景绘制避开图像。相同尺寸只更新图像，状态文字和传输进度单独刷新。F11 在当前显示器进入无边框全屏，隐藏本地控件。输入和绘制共用等比缩放后的矩形，黑边不接收点击。

[独立直连](DIRECT.zh-CN.md)入口提供“远程控制”和“仅观看”，连接后通过会话菜单操作键鼠、剪贴板和文件。Windows 被控端可在共享前或首次确认时按完整设备码授权，期限为 1、7 或 30 天。已授权操作在有效期内复用原会话，重连不会自动延长授权。12 位短号只供辨认。新的直连主机回调可缩小请求范围，保持原工厂、NGD1 格式和站点票据校验。

### 本机验证

- Windows Release 原生回归 40/40 通过，另通过 TLS 测试、16 项打包测试和脚本检查。测试采用隔离存储，未运行真实系统凭据用例。
- 在 1920×1080 隔离桌面向原生窗口输入合成帧。在旧版窗口、全屏各采样 120 次，每次视频绘制前都能检测到背景覆盖。旧版全屏仍有 16 个控件，视口为 1540×826。新版独立和站点入口各测窗口、全屏两种状态，每种状态 120 轮移动和点击，轮换左、中、右键。480 轮中未检测到背景覆盖，480 次状态更新均未多画视频。全屏视口为 1920×1080，本地控件全部隐藏。另检查了仅观看拦截输入、最大化切换、显示变化、断开恢复和授权对话框。
- `remote-direct` 用本机 TLS 回环拒绝越界和缺少观看的两种授权。有效会话中上传 327,697 字节的二进制文件，发送鼠标移动及左键按下、松开事件，刷新目录再下载。交换目录中的文件和下载副本逐字节一致。鼠标坐标、事件顺序和授权回调次数符合预期。
- 已构建独立 ZIP、完整绿色 ZIP 和安装程序。两份 ZIP 内程序均与原生构建结果一致，包内摘要与 `dist` 下六份校验清单均通过。独立 EXE 为 7,112,704 字节，完整 EXE 为 7,634,944 字节。

本轮未在两台物理电脑间复测连续捕获、编解码、实际输入和弱网。上轮 Windows 资源采样于 12 月 25 日 12:36（北京时间）因旧实例已退出而中断，持续约 26.2 小时，未达到 72 小时。8 小时远控和跨设备完整矩阵仍待验收。

### 工作区清理

直接清理 2,765 个已核对的生成文件、共 370,573,025 逻辑字节（353.41 MiB）。包括原生构建缓存、旧测试程序、截图和重复日志、临时对比程序、Python 缓存、已解压的工具压缩包以及 OpenSSL 重复库和对象文件。保留当前发行包、已安装工具、上游源码检出、长稳采样和失败记录。工作区内仅发现上游 NetBird 源码附带的 16 KiB 测试数据库，未发现可删的旧业务数据库。

## 2026-12-24 原生远控界面与清理收尾

`8aa708b` 重构 Windows、Linux、macOS、Android 和 iOS 的远控界面，参考 [RustDesk 和 Remmina 的交互组织](REMOTE_UI.zh-CN.md)。连接、共享、远程画面和会话工具分别展示；移动端活动会话优先显示画面，并按窗口宽度排列工具。权限默认仅观看，其他操作仍按本次实际授权启用。

展示组件分别放在 Windows `remote_window_ui`、Linux `RemoteWorkspace`、Apple `RemoteWorkspace.swift` 和 Android `RemoteCard` / `RemoteStage` / `RemoteTools`，继续复用原有连接、身份、媒体和传输模块。Android 站点断线清理移至页面根部，避免活动会话隐藏连接面板后停止清理；文件工具补齐已下载文件入口。`bc10594` 修复 Android 紧凑布局尺寸的作用域；`1890779` 将 Linux 长授权说明换行、授权操作纵向排列，避免挤压画面。

### 平台构建

| 平台 | 对应源码 | 工作流结果 |
| --- | --- | --- |
| Windows | `8aa708b` | [51524813365](https://github.com/sck03/NetGo/actions/runs/51524813365) 成功 |
| Linux | `1890779` | [51567583289](https://github.com/sck03/NetGo/actions/runs/51567583289) 成功 |
| macOS ARM64 | `8aa708b` | [51524813187](https://github.com/sck03/NetGo/actions/runs/51524813187) 重试成功 |
| macOS Intel | `8aa708b` | [51525087365](https://github.com/sck03/NetGo/actions/runs/51525087365) 成功 |
| Android ARM64 | `bc10594` | [51531450691](https://github.com/sck03/NetGo/actions/runs/51531450691) 下载限流后重试成功，APK/JNI/JVM 检查通过 |
| iOS | `8aa708b` | [51524813585](https://github.com/sck03/NetGo/actions/runs/51524813585) 成功 |

Linux `1890779` 补充修改在 Debian 项目隔离目录通过两个入口构建、GTK 启动检查、原生 30/30 和独立归档校验；[GitHub 工作流 51567583289](https://github.com/sck03/NetGo/actions/runs/51567583289)成功。Windows 六项相关原生回归通过，隔离桌面核对无效/有效邀请、默认观看权限、840×630 客户区的最小窗口和 100%/150% 缩放。Linux 以 Xvfb 截图核对布局，中文字体仅下载解包到测试项目中，未修改系统安装。

Windows 独立 ZIP、完整版绿色 ZIP 中的 EXE 与 Linux 独立 TAR 已重新核对，修正本地 Windows 旧摘要，并验证 `dist/` 中全部六份 `SHA256SUMS`。本轮 `NetGo.exe` 为 7,617,536 字节，`NetGoRemote.exe` 为 7,097,344 字节，Linux 独立 TAR 为 617,929 字节。程序包保留在本地 `dist/`，本轮未发布正式 Release。

### 本轮直接清理

按用户明确要求直接删除已审查的无用产物。清理前核对目标均在 `E:\NetGo` 内，没有 Git 跟踪源码、路径链接或正在使用的程序；清理后确认 79 个目标均已移除。共清理 5,279 个文件、606,304,848 逻辑字节（578.22 MiB），与此前各轮数字分开记录。

主要目标包括 `.cache/native-build`、旧 `review-20261223` / `analysis-20261223-231142` / `refactor-20261223` 测试构建、重复原生程序、过期日志、界面预览程序和对象文件、可重建上游验证副本与 Python 缓存。上游副本中的测试数据库一并移除；未发现需清理的业务数据库。没有使用手工清理隔离目录，未删除当前工具链与发行包。清理后 `.cache` 文件逻辑大小约 7.30 MiB，主要为仍在运行的旧实例及其采样证据，后续采样会继续增长。

界面预览实例已正常关闭，PID 66040 的原 Windows 实例和 72 小时资源采样继续保留；本地及 GitHub 仅有 `main`。采样期间同一隔离桌面进行过界面缩放检查，不能将资源记录当作受控纯空闲基准。8 小时连续远控此前已提前结束，仍未通过；服务端 72 小时、移动实机、物理桌面、弱网、安装与完整跨设备矩阵仍待验收，发行门槛保持关闭。

## 2026-12-24 代码收尾与第十阶段安排（基线 de801a6）

本轮按原分析的阶段顺序整理，先收尾前九阶段的源码、文档和必要回归，再进行第十阶段实机验收。下方 2026-12-23 的十项表采用另一种分组，不应将其序号与原分析逐项等同。版本仍为 `0.3.0-dev`、API v2、schema 10；查看端 ABI 4，主机 ABI 升为 5，同版构建，不增加旧接口兼容。

| 原阶段 | 本轮源码交付 | 完成边界 |
| --- | --- | --- |
| 1 生命周期与授权 | 会话首次关闭保存原因和时刻，重复关闭不重复审计；授权、主机或账号变化不改写已结束历史。直连期限由每条连接执行。 | 已完成本轮代码及回归；休眠、真实撤权和重连在第十阶段验证。 |
| 2 契约和界面 | 后端与 Web 同步主控设备和结束原因；翻页保留草稿，不将离开本页误报成数据冲突。原生端共用主机状态与能力校验。 | 前端 83 项、类型检查、生产构建及 10 个视口浏览器回归通过。 |
| 3 核心和平台边界 | Windows 确认、限时授权和弹窗生命周期拆入 `remote_consent`；主机及查看端复用视频格式规则。三个桌面端共用身份与授权 C 模块，平台只提供存储和登录启动适配。 | Windows 隔离回归 39 项通过、另 1 项真实凭据用例未执行；Debian 原生 30/30。Apple 回调已适配 ABI 5，平台编译另列。 |
| 4 独立产品入口 | Windows `build-windows-client.ps1 -RemoteOnly`、Linux `build-linux-client.sh --remote-only`、macOS `build-macos-client.py --remote-only` 均跳过 VPN 引擎构建。Mac 独立 App 不启动站点连接服务，使用独立身份和设置。发布清单收录三个独立包并校验摘要和构建程序。 | Windows 和 Linux 独立包本地构建及完整 ZIP/TAR 校验通过；Mac ARM64 完整客户端及独立 App 构建、启停和发布暂存通过[工作流](https://github.com/sck03/NetGo/actions/runs/51475153778)。系统安装、卸载和回滚仍待实测。 |
| 5 身份和无人值守 | Windows、Linux、macOS、iOS、Android 接入持久直连身份。三个桌面被控端共用最多 12 台设备、1/7/30 天、权限子集、撤销和独立登录恢复规则。Linux/macOS 新增可信设备界面和原 IP 恢复；连接期限同时受墙钟及单调时长限制。 | 原功能缺口已接入源码。Windows 及公共模块回归、Debian 30 项、Android JNI 和 C11 ABI 编译通过；Apple/Android 完整平台构建另行核对。系统凭据、Keystore/TCC/门户及登录恢复的实际交互留到第十阶段验证。 |
| 6 媒体与交互 | 采集写入连接持有的有界缓冲，排队至发送结束期间保持地址和内容稳定，去掉逐包复制；继续保留输入优先、背压和关键帧恢复。 | TLS、传输与媒体回归通过；真实显示帧率、首帧与输入响应待实测。 |
| 7 心跳、存储和资源 | 空闲主机 5 秒、有会话 3 秒心跳，绑定会话立即唤醒；按快照建立有效设备租约索引；认证失败计数使用固定 60 个时间桶。系统存储不再占用状态锁。 | Go 全量 race/vet 通过；Debian 上七个 Go 包回归通过（跨编译测试程序，非 Linux CGO/系统服务验收）。 |
| 8 精简和版本文档 | 删除重复确认及媒体复制路径，同步主机 ABI 5、独立入口与发布范围。清理确认可重建的 Go/Gradle 缓存、旧原生测试构建和 Linux 测试程序。 | Python 工具 75 项，74 通过、1 项限 Linux 跳过；8 个清理目标共 4,858,114,823 字节，残留文件核对为 0；本地及 GitHub 分支均为 main。 |
| 9 扩展评估 | 明确独立直连、站点网络与移动端角色；本轮增加 Linux 独立包发布，其他入口仍共用远控核心。 | 移动端仅主控，Web 仅管理；公共会合、自动打洞、独立中继、移动被控及 Web 主控未实现。 |
| 10 实机验收 | 双机媒体/输入探针、实际 Windows 程序的身份、重连和撤销已验证，详见下方实测记录。 | 第十阶段未完成；8 小时远控提前结束，72 小时 Windows 资源采样仍在运行；49 项矩阵和 A01–A33 不因本地回归而改成 PASS。 |

因此，不能回答“第一到第十阶段都已完成”。第五阶段原先缺失的跨平台持久身份和桌面免确认授权现已补齐源码，并继续核对平台构建；第十阶段尚未通过。当前无人值守范围仍是用户已登录的桌面，不包含登录前、跨用户或安全桌面控制。移动端保持主控角色。

持久身份不依赖站点凭据：Windows 使用凭据管理器，Linux 使用当前用户拥有的 0700 目录及 0600 原子文件，Apple 使用不参与同步且限定本机的钥匙串项，Android 使用 Keystore AES-GCM 和不参与备份的原子文件。损坏或读取失败不会被当作“缺失”而悄悄换身份。公共授权模块 ABI 1，格式统一为 v3，不读取旧版授权；Windows 保留原 v1 身份，升级后重新确认免确认设备和登录恢复。

Linux 的登录恢复单独注册 XDG 启动项；首次在共享中启用时重新打开媒体，以请求门户允许的持久许可。macOS 使用系统登录项且与站点恢复互斥，系统仍可要求批准。两者仅等待原 IP 和当前用户桌面最多 60 秒；锁屏、会话切换、撤销或主动停止时停止共享，不绕过门户或 TCC。

Debian 测试环境缺少部分桌面采集和 H.264 运行库。依赖仅下载并解包至远端项目的 `.tools/`，未更改系统安装。修正测试程序执行权限后，store、api、client、accounts、remote、diagnostics、model 七个包通过；这不能替代 Linux 原生 CGO 服务和安装验收。双机媒体测试按本轮顺序暂停。

提交 `64459e9` 的 [Android APK/JNI/JVM](https://github.com/sck03/NetGo/actions/runs/51475153704)、[Linux 桌面及独立包](https://github.com/sck03/NetGo/actions/runs/51475153793)、[Linux 服务端](https://github.com/sck03/NetGo/actions/runs/51475153828)、[VPS 节点](https://github.com/sck03/NetGo/actions/runs/51475153888)、[Windows](https://github.com/sck03/NetGo/actions/runs/51475153842)、[iOS](https://github.com/sck03/NetGo/actions/runs/51475153728)及 macOS 两种架构工作流全部通过。前九阶段本轮源码收尾和对应构建完成。本机 Windows 隔离 39 项、TLS、PE 导入与预算校验，以及两份 Windows ZIP/EXE 一致性已通过。该基线 `NetGo.exe` 7,609,856 字节，`NetGoRemote.exe` 7,089,664 字节，Linux 独立 TAR 614,232 字节。构建和组件回归不计为第十阶段实机 PASS。

### 第十阶段 · 当前 Windows/Debian 实测

按用户提供的设备范围，其他平台实机暂缓。Windows 使用隔离背景桌面，Debian 13 使用项目内 Xvfb；这些结果验证生产采集/解码/输入适配器及实际程序行为，不代表全部物理桌面、站点网络或安装场景。

- Windows 查看 Debian：20 秒解码 597 帧，首帧 166 ms，收到文本输入成功回执，Debian 查询到鼠标已移动至测试位置。
- Debian 查看 Windows：20 秒解码 580 帧，首帧 502 ms，Windows 使用 GPU H.264；测试窗口收到 `ngprobe`，鼠标位置及输入回执均确认。两组均为解码统计，不是显示器呈现帧率。
- 实际 Windows 独立程序使用项目内绿色测试目录；保存 Debian 控制端限时授权，关闭后以真实登录启动参数重新打开。设备码保持不变，原 IP 自动共享；三次免弹窗重连首帧分别为 565、348、345 ms，均收到输入回执。
- 逐台撤销后，Windows 共享监听及登录启动项均关闭，随后连接失败；系统凭据往返独立用例通过。当前仅验证程序重启与启动参数，未进行用户注销或系统重启。
- 2026-12-24 10:24:57（Asia/Shanghai）启动 8 小时 Debian→Windows 连续远控及 72 小时 Windows 资源采样。远控进程随后提前结束，未达到 8 小时，不能标为 PASS；原因尚未定位，不继续频繁盯测。原 Windows 实例和 72 小时资源采样继续自行运行。该采样对应此前程序，不是新界面的长稳结果，也不能单独完成 S03 的恢复验收；服务端 S02 尚未运行。

验收矩阵仍保留完整用例要求：49 项未全部执行、8/72 小时未完成，发行门槛 CLOSED。音频因隔离桌面没有独立输出端点尚未测试；现有 Debian 服务为较早的实验部署，未为测试替换其服务和数据。

## 2026-12-23 十阶段重构与交付（基线 6470481）

版本 `0.3.0-dev`，API v2，schema 10。Windows 站点版与[独立直连版](DIRECT.zh-CN.md)有不同入口，共用会话和媒体实现，不会在站点拒绝访问后自动转为直连。本节记录本轮代码、验证结果及未交付能力；下方是历史记录。**不能把本机通过的回归测试当作任意两台设备互控或系统级无人值守的验收。**

| 阶段 | 本轮交付 | 范围和剩余工作 |
| --- | --- | --- |
| 1. 状态与恢复 | 恢复请求指定唯一站点，重新核对配置和信任身份；手动登录取消旧恢复意图，隔离迟到回调。分开测试主动取消及超时。 | 真实换网、换账号和重启场景待测。 |
| 2. 接口与界面 | 原生端默认仅观看，键鼠、声音、文本剪贴板、上传和下载独立选择。管理端区分主机就绪和实际准入，限制初始密码展示，忽略旧请求结果。 | [主机及查看端 ABI 均为 4](INTEGRATION_CONTRACT.zh-CN.md)，同版构建，不保留旧双布尔接口。 |
| 3. 桌面生命周期 | 拆分 Windows 主机和查看端回调、系统凭据访问及测试替身；连接按次保存权限快照，运行时按实际授权收窄。 | 覆盖 64 种能力组合；双角色并发及实机媒体仍待验证。 |
| 4. 设备与授权 | Windows 直连最多保存 12 台可信控制端，逐台限制权限和期限（1、7、30 天）；增删或替换授权后需重新确认登录恢复。站点恢复绑定站点、账号和设备。 | 不沿用原单设备授权，不代表同时支持 12 个会话。真实系统凭据、休眠、撤权和换 IP 待测。 |
| 5. 存储和空闲开销 | 空闲心跳按需查询、合并短时间内的重复写入，有会话时保留完整检查。远控历史实时过滤关闭超过 24 小时的记录，分页游标不依赖上一条仍存在。 | 见[心跳和体积基准](PERFORMANCE_BASELINE.zh-CN.md)；尚无目标机器混合读写及长期资源曲线。 |
| 6. 交互和传输 | 输入在入队前校验，复用读取逻辑；视频有积压且可继续接收时不额外休眠，保留背压；减少传输空闲分配。验收日志和附件分块处理。 | 回环及压力测试不代表双机弱网、GPU 帧率或首帧延迟达标。 |
| 7. 跨网直连 | 共用邀请生成和解析；桌面被控端可填写已配置的对外地址，监听地址保持不变。 | 需要路由可达、已有虚拟网络或自行配置的 TCP 映射；无公共会合、自动打洞或独立中继。 |
| 8. 安装与恢复 | Windows 校验交互桌面，锁屏、断开或注销时停止共享；直连恢复只等待原 IP，最长 60 秒。已构建安装包和绿色版。 | 仅支持已登录的用户桌面；未提供登录前、跨用户或安全桌面控制。未实际执行系统安装、卸载及回滚。 |
| 9. 移动端与 Web | Android、iOS 接入邀请地址预检和逐项权限；Web 维护站点、授权与历史。 | 移动端仅主控，未提供移动被控或浏览器控制端。完整 APK、Apple 和 GTK 构建及实机权限交互需另验。 |
| 10. 发布验收 | [独立桌面套件](../tests/network/README.zh-CN.md)覆盖 15 个方向 × 2 种模式、10 项集成、6 项授权和联网、3 项长稳。核对设备角色、源码提交、双时钟时长及人工审阅。 | [49 项均为 NOT-RUN](NETWORK_ACCEPTANCE.zh-CN.md)，门槛 CLOSED。需实际双机、8 小时远控及 72 小时服务、恢复和重连验证。原网络 A01–A33 另行验收。 |

本地验证：Go 全量 `-race`、Windows/Linux amd64 `vet`，前端 81/81、类型检查和生产构建，管理端浏览器 10 个视口（320–1366 px）。Windows Release 隔离 CTest 38/38，另列的真实系统凭据用例未执行；生命周期用例连续 20 轮、TLS 回环、C11 ABI、传输和编解码器自检通过。Android JVM 7/7 及传输存储测试通过。Python 工具 73 项中 72 通过，1 项因仅适用 Linux 符号链接而跳过。

本机 Release `NetGo.exe` 为 7,561,728 字节（减少 48,128），`NetGoRemote.exe` 为 7,040,512 字节（增加 19,456）。安装脚本计划、安装包自检、分发清单 21 条摘要、两份 ZIP 完整性及包内 EXE 一致性已核对。Linux amd64 只交叉构建并验证了四个 Go 程序和清单，不包含 Linux 上游 CGO 服务。构建产物不提交到 Git。

## 2026-12-23 独立直连与站点修复

基线 `cf76cb5`，0.3.0-dev / API v2 / schema 10。以下按九个工作项列出实现和验证，区分源码接入、本地测试与设备验收。使用步骤见[独立直连](DIRECT.zh-CN.md)。本节取代旧记录中“必须先连接站点”和“只有一个程序入口”的通用表述；原站点模式仍遵循原授权边界。

| 工作项 | 实现和证据 | 验收边界 |
| --- | --- | --- |
| 1 连接和恢复 | 连接、引擎与路由成功后再保存恢复凭据；续期使用新租约，记录实际安装的路由；仅远控账号不再等待不存在的资源 | Go 竞态测试及 Windows 状态测试；真实系统网络变化仍待验收 |
| 2 直连与站点解耦 | 独立主机和查看端工厂，共用媒体、键鼠、剪贴板与文件传输；不自动降级 | [TLS 回环](../packages/remote-client/tests/direct_tests.cpp)不使用站点服务，未覆盖公网 NAT |
| 3 双端身份和授权 | 邀请固定主机公钥；双方验证持钥，取请求与主机能力交集。没有本机授权不发送画面；心跳超时结束连接 | 回环使用模拟媒体，真实采集和跨设备输入待验收 |
| 4 Windows 无人值守 | 可单独保存一个可信设备、选择登录后恢复、随时撤销；与站点登录项分离 | [设备授权测试](../apps/windows/tests/direct_device_tests.cpp)使用内存替身，未写入用户的系统凭据或登录项 |
| 5 多平台接入 | Windows 独立程序及完整客户端入口；GTK 和 macOS 支持逐次确认；Android/iOS 提供控制端入口 | 本轮仅本地构建 Windows；其余平台需构建及真机交互验证 |
| 6 前后端契约 | 首次消费票据记录授权生效时间，Web 分开展示未生效和有效时长；同步站点虚拟网段校验、主机选择和授权草稿 | Go、生成类型、前端单测与生产构建；不将本地直连写入站点审计 |
| 7 性能和资源 | 事务外并行确认两端网络状态，事务内重新核对；复用输入缓冲，无路由时跳过冲突枚举 | [实际体积和测量边界](PERFORMANCE_BASELINE.zh-CN.md)；未重测机械盘 P95 和端到端帧率 |
| 8 构建发布 | Windows 独立目标不链接 VPN 连接库，独立 ZIP 检查文件清单、CRC 与摘要；加入平台发布流程 | 独立 ZIP 与完整原生 EXE 本地检查，不等于完整站点安装包验收 |
| 9 文档和交付 | 更新操作、构建、协议和验收说明；本地生成物按仓库规则隔离，发布包不携带开发缓存 | 生成物不入 Git，手工清理目录由使用者最终删除 |

本地验证：Windows `verify.ps1` 全部 16 项通过，已用 `verification.py check` 复核源码、日志和产物摘要。包括 `go test -race ./...`、`go vet ./...`、脚本检查、Vue 类型检查和生产构建；前端 80/80；Python 工具 68 项中 67 通过、1 项因仅适用 Linux 符号链接而跳过；Windows Release CTest 38/38，并以 `-RemoteOnly` 重跑其中 2 项，另有 TLS fixture、PE 导入表和体积预算检查。管理端浏览器测试通过 320–1366 px 共 10 个视口；Android 直连地址分类通过 JVM 单测，不等同于 APK 构建和系统权限实测。实际双机、跨平台 GPU、弱网、休眠和 8/72 小时长稳仍需单独验收。

## 2026-12-15 六阶段进展

本轮基线为 `36efebe`。NetGo 保留一个安装和登录体系。VPN 资源访问、远程观看、本机共享分别管理。仅远控账号可以不分配 LAN 资源，仍需要同站点在线租约、显式远控授权和被控端允许。当前无人值守范围为已登录的用户桌面。

| 阶段 | 本轮实现与证据 | 尚需验证 |
| --- | --- | --- |
| 1 缺陷修复 | 保存账号和资源时提交独立快照，过期请求不会关闭新草稿。用户名校验统一。原生端识别本机确认、授权免确认及未知状态。会话计数使用索引。 | 真实系统登录项和权限变更 |
| 2 远控解耦 | Windows 共享与查看使用独立工作线程，按需启动进程内媒体框架，会话结束释放编解码器。macOS 分别停止观看和共享，区分用户选择与系统登录项状态。Linux 登录启动设置失败时回滚。 | 同时主控和被控、网络恢复、远控异常时 VPN 的独立性 |
| 3 模块与契约 | 提取 Windows 状态、Linux 主机选择与视口、Apple 共享和移动端清单模型。Web 复用编辑逻辑，区分管理摘要和原生连接信息，移除未消费的原生清单类型。Go、C++、Swift、Kotlin 共用主机样例，三种原生语言另核对 19 个状态与错误提示。 | 真机交互、权限变化和平台差异。未将局部拆分视为全部历史代码清理完成 |
| 4 资源和性能 | 三个桌面端可选择共享画质。优化 SQLite 容量查询和空闲清理预检查。完成 Windows 离线采样、300 轮软件编解码、TLS 回环文件与合成视频并行及虚拟时钟延迟恢复测试。见[性能基线](PERFORMANCE_BASELINE.zh-CN.md)。 | 真机弱网和传输并行、GPU 编码、长时间内存及资源回收 |
| 5 跨设备 | Go 双角色测试用两台逻辑设备覆盖同账号、跨账号、无 LAN 资源、双向建立和单向撤权。双角色与无人值守相关用例通过 20 轮 race。 | 15 组真机及网络场景未执行。A01–A33 本轮为 NOT-RUN，I01–I10 未完成 |
| 6 部署验收 | 本机 HTTPS 50 并发，两类负载各 15,000 次请求。用户列表三轮 P95 为 36.84–57.05 ms，四接口混合读取为 22.51–24.33 ms。记录空闲资源及进程退出结果。见[集成契约](INTEGRATION_CONTRACT.zh-CN.md)。 | 8 小时远控、72 小时服务与无人值守、目标服务器混合读写 P95、首帧及显示帧率未验收 |

### 本轮本机回归

- Go 全量测试、全量 race、vet 通过。重新生成 TypeScript 契约后内容一致。
- 前端测试 78/78、严格类型检查和生产构建通过。浏览器在 320–1366 px 的 10 个视口完成联调，收到 290 个成功 API 响应。
- Windows 原生 CTest 36/36 和 TLS 回环通过。媒体框架启动失败后并发重试、共享线程、Linux 资源快照、视频流控、采集节奏、主机清单各重复 100 次通过。Linux 快照为可移植组件测试，未启动 GTK。
- Python 工具测试 64 项通过，1 项限 Linux 跳过。远控检查脚本通过。`98662ca` 在 Windows 隔离桌面重开离线窗口后保留 60 FPS 画质档位，主动关闭后退出码为 0，未发现残留 NetGo 进程。未测量显示帧率。

### GitHub Actions

下表按提交列出实际触发并成功的工作流。构建成功不代表已发布，也不等于跨设备验收。

| 提交 | 通过的工作流 |
| --- | --- |
| `0d052a0` | 8 项，Windows、Linux 桌面、macOS、iOS、Android、Linux 服务端、VPS 节点、Web 浏览器回归。包含 `f79ad8a` 对 HTTP 取消测试时序的修正 |
| `6198d4c` | 7 项，以上五个客户端、Linux 服务端、VPS 节点。覆盖共用远控提示契约 |
| `3b9b5da` | 6 项，Linux 桌面、macOS、iOS、Android、Linux 服务端和 Web 浏览器回归 |
| `98662ca` | 1 项，[Windows 客户端](https://github.com/sck03/NetGo/actions/runs/49542753826)，包含媒体生命周期修复 |

## 2026-12-14 历史验证

当时版本为 0.3.0-dev，API v2、schema 10，主机 C ABI 4、查看器 C ABI 3。以 `639a9a6` 为基线，前四轮源码依次为 `c97b881`、`182ee9e`、`378426a` 和 `ab9f17a`。2026-12-14 的后续提交覆盖关键帧恢复、采集和 GPU 调度、SQLite 写锁复用、管理端窄屏布局及账号创建补偿。提交 `4245249` 分离 HTTP 路由注册与协议检查，将管理端请求逐一对应到服务端路由。

## 13 项核对

| 项目 | 本次改动与验证 | 尚需验证 |
| --- | --- | --- |
| 1 架构与稳定性 | 保持服务端决策、存储事务、平台桥接和共享会话分层。计数、查询、输入回执、视频反馈各有独立实现和测试 | 生产规模的资源曲线 |
| 2 项目测试 | Go 默认 25 个测试包，启用 `browser` 后合计 26 个包通过。API/契约/账号包 race、vet 和模块完整性通过。前端 76/76、契约重生成、严格类型检查和生产构建通过。浏览器回归覆盖 10 个视口，账号补偿超时与重启测试独立重复 20 轮。Python 工具测试跨平台覆盖 64 项 | 各平台安装和跨设备联调 |
| 3 七项缺陷 | 下表记录每个修复及覆盖范围 | Apple、Android 实机交互 |
| 4 前后端一致性 | 24 个管理端方法与 22 条管理路由、2 条共享路由双向核对通过。HTTPS 浏览器测试联调真实 Go API 和 SQLite，在 320–1366px 的 10 个视口收到 290 个成功 API 响应。设备和会话独立分页，诊断和远控字段与生成契约同步 | 真实 Dex 部署、各平台 SDK 的实际计数 |
| 5 服务端性能 | 短写每批最多 64 项，慢提交后事务外最多等 8 ms。改名只更新目标行并追加审计，同名不改写；SQLite 同一外层事务在首次获得写锁后复用写锁。Debian 每次混合操作分配由 252 降至 238 次、字节下降约 10.7% | 机械盘 50 并发 P95 未稳定低于 150 ms，尾延迟无稳定改善 |
| 6 客户端资源 | 五处网页轮询在隐藏时暂停，恢复时立即刷新。Windows 未连接时，最小化窗口的主程序及代理合计处理器周期比可见时少 78.4%。Linux 非活动空闲窗口 5 秒刷新。Android 复用未变状态 | 已连接和后台共享、其他桌面平台、长期空闲 CPU 低于 1% |
| 7 远控对照 | 参考 [kuku-remote 对照版本](https://github.com/kukuvm/kuku-remote/tree/5c7b137423c2ebd1bbda5b9f14ff15c2095e3f4b)。增加绝对截止时间采集节奏、自适应降档/恢复、GPU 输入样本池及 DXGI 恢复。RX 580 隔离桌面动态探针四轮共提交并解码 1,196 帧，回读序号变化 1,191 次 | 其他驱动、真实弱网、端到端显示及跨平台网络自适应 |
| 8 模块化 | Web 请求、分页、轮询、搜索、诊断展示分层；短写、元数据和版本规则拆分。视频节流、采集节奏、编码输入保留分别封装；新增诊断面板独立组件和可重复运行的浏览器回归 | 桌面主窗口仍承担部分平台调度 |
| 9 无效代码与数据 | 设备列表仅返回展示与清理字段，移除旧设备分区及无用分页参数；账号无关联资源时跳过资源查询；远控拆分主机摘要、会话与历史。已清理本轮确认可重建的原生测试产物、日志和缓存 | 仍由原生端消费的接口已保留 |
| 10 版本策略 | 同版本构建。未引入旧 API、旧数据库迁移或重复实现。锁定的 NetBird `6d4814d` 上 37 个文件通过补丁检查 | 需按平台成套发布 |
| 11 集成 | Windows 原生 CTest 31/31、Debian 13.8 amd64 26/26 通过。Windows 合成序列由 Debian 从头和中途分别解出 30/30、15/15 帧。amd64 和 arm64 镜像通过隔离启动和恢复检查 | 真实网关与宿主网络、升级回滚、双机远控、弱网、网络切换与睡眠恢复。A01–A33、I01–I10 未全部验收 |
| 12 性能目标 | JS gzip 50.32 kB。含审计的机械盘混合基准每轮 5,000 次，50 并发 P95 中位数从 222.55 升到 250.90 ms，未达 150 ms。Windows 动态探针均衡档解码 28.1–28.4 FPS、快速档 31.5–31.6 FPS。见[完整测试条件](PERFORMANCE_BASELINE.zh-CN.md) | 端到端首帧低于 2 秒、稳定显示 30/60 FPS、远控 8 小时、服务端 72 小时未验收 |
| 13 交付与清理 | 本地和远端只保留 `main`。已清理测试程序、日志、截图和可重建缓存，按[各轮清点](#本地磁盘整理)分别记录。路由复测清理后工作区逻辑大小约 1.02 GiB，文件存储约 741.06 MiB | 保留仍在使用的构建依赖、业务数据和 Git 历史 |

## 七项缺陷逐条回归

| 缺陷 | 验证方式与结果 |
| --- | --- |
| 修改到期时间导致权限丢失 | Go 与 Vue 测试保留原有不可用权限，禁止新增不支持的权限。实际能力仍取交集 |
| 分页失败后游标错位 | 选择器、管理页和通用查询回归覆盖失败、重试、旧响应与轮询合并 |
| 重返审计仍显示历史页 | 切页测试确认重新读取最新记录 |
| 网关与全节点流量混用 | Go 用两个节点检查字节计数，覆盖直连、两类中继和中继地址未知 |
| 诊断与后台统计不一致 | CLI 和管理端共用 `AdminSummary`，计数回归通过 |
| 输入中断无反馈 | 原生回归覆盖队列过期、失焦、取消、仅按 ID 回执和部分输入。移动端增加等待超时、迟到回执隔离和草稿保留 |
| Apple 小屏控件不可达 | SwiftUI 主页面改为纵向滚动，操作栏横向滚动，键盘可交互收起。源码检查已做，需真机确认触摸滚动与远控手势 |

### 管理端路由契约

`4245249` 将公开路由、需登录的路由和协议检查从 `Server.Handler` 拆开。注册顺序和请求处理顺序保持不变，协议版本字符串在组装处理器时计算一次。

[Go 测试](../internal/api/admin_routes_test.go) 从实际注册函数收集管理路由，对照[共享样例](../tests/contracts/admin-routes.json)，同时纳入站点导出与停止远控会话两个原生端共用接口。[前端测试](../tests/frontend/admin-routes.test.mjs) 逐个调用 `adminAPI`，检查请求方法、路径、标识和查询参数编码。新增管理路由、遗漏管理方法、重复映射或样例不一致会使对应测试失败。字段类型继续由 Go DTO 生成。路由样例覆盖每个方法的一种调用，其他参数组合与业务结果由相应功能测试覆盖。

### 管理端长字段溢出回归

[浏览器回归](../tests/browser/admin.py) 使用生产 Vue 页面、Go HTTPS 服务、临时 SQLite 文件库和测试身份提供方，预置各 51 个账号、设备和租约，覆盖长账号名、邮箱、资源名、审计动作和完整设备标识。已修复账号、权限、资源、诊断和审计页面的横向溢出。窄屏逐字段展示长值，宽屏保留语义表格。

在 320、360、390、480、481、700、701、768、1024、1366px 视口逐一检查布局、分页、页面异常和 API 状态。每个视口先改名再同名保存，共提交 20 次。[Go 断言](../tests/browser/admin_test.go) 核对最终编辑版本为 10、更新审计为 10 条、授权版本仍为 0。`61730e3` 在 Windows 上复测每个视口收到 29 个 2xx 响应，共 290 个。响应数是实测值，后台轮询可能改变总数。

`61730e3` 补上了没有 HTTP 响应的请求失败检查。每个视口至少要收到一个本地 API 响应；非 2xx、页面异常、连接重置或写入中断都会使测试失败。切页和退出时允许取消旧读取，因此仅忽略 Chrome 对 GET 报告的 `net::ERR_ABORTED`。本机另用 Chrome 路由模拟正常响应、零响应、503、302、连接重置、GET 取消和 PUT 中断，七种情况均符合预期。

`3954ee2` 增加[独立的浏览器工作流](../.github/workflows/test-admin-console.yml)。`main` 上的管理页面、共享 UI、Go 内部包、浏览器测试、相关依赖或构建配置变化时自动运行，也可手动触发。它只读仓库，在 Ubuntu 24.04 上用 Chrome 和 Playwright 1.63.0 运行同一套回归，不上传发行包。测试使用回环自签证书和模拟身份提供方，真实 Dex 登录与部署证书仍须单独验收。

本机需安装 Chrome 和 Python Playwright。先构建生产页面，再编译测试，以便 Go 嵌入本次构建的页面：

```powershell
./scripts/run-local.ps1 npm run build
./scripts/run-local.ps1 go test -count=1 -tags browser ./tests/browser
```

### 账号创建补偿超时回归

曾有一次全量测试中 `TestLostCreationResponseRecoveredAfterRestart` 达到测试期限；独立连续 40 次、全量两轮及 race 测试均通过。未据此修改生产超时。新增确定性 HTTP transport 回归，让上游查询或删除的第一次响应丢失并返回 deadline exceeded，再关闭并重开 SQLite 文件库，验证状态、退避时间和待办期限已持久化；期限之前不会重试，到期后可恢复。查询超时时保留待确认意图并最终查找/删除；删除超时时保留已解析 ID，重试直接按 ID 删除，不重复创建或重新查询。专项连续 20 轮、账号包 race 连续 5 轮通过。

## 远控对照范围

按 `5c7b137` 的源码核对三个行为。未在相同硬件和网络下运行两个产品，无法给出性能排名。

| 对照项 | kuku-remote | NetGo 已验证范围 |
| --- | --- | --- |
| 解码积压 | [H.264 解码器](https://github.com/kukuvm/kuku-remote/blob/5c7b137423c2ebd1bbda5b9f14ff15c2095e3f4b/src/utils/h264Decoder.ts#L896-L1004) 统计队列并限制主动请求关键帧的频率 | [VideoInbox](../packages/remote-client/include/remote_video_flow.hpp) 最多保留 16 包、8 MiB。等待 100 ms、积压 4 包或出现缺口时以 NGR2 kind 15 请求关键帧。查看端在同一恢复期内按 750 ms 节流，主机按 250 ms 节流 |
| 采集节奏 | [Windows 主机](https://github.com/kukuvm/kuku-remote/blob/5c7b137423c2ebd1bbda5b9f14ff15c2095e3f4b/src-tauri/src/desktop_host_windows.rs#L8076-L8110) 按目标帧率和屏幕刷新率调整采集间隔 | [CapturePacing](../packages/remote-client/include/remote_capture_pacing.hpp) 使用单调时钟绝对期限、空闲降频和超时降档/逐级恢复；编码器输入样本池化且有界。测量边界见[动态画面基准](PERFORMANCE_BASELINE.zh-CN.md#2026-12-14-windows-采集节奏复测) |
| 会话指标 | [远控界面](https://github.com/kukuvm/kuku-remote/blob/5c7b137423c2ebd1bbda5b9f14ff15c2095e3f4b/src/components/RemoteStageView.tsx#L3357-L3450) 显示 RTT、FPS 和传输信息 | 共享查看器每 2 秒生成 `video.stats`，Windows、Linux、Apple 和 Android 均有显示入口。FPS 统计解码器接受的帧数，实际显示帧率需另测 |

## 验证范围

- `61730e3` 在 Windows 通过 `go test -count=1 -tags browser ./...`，共 26 个有测试的包，含 Chrome 回环 HTTPS 专项。前端 76/76、Vue 类型检查和生产构建复测通过。
- `4245249` 在 Windows 通过 `go test -count=1 ./...`、API/契约/账号包 `-race`、`go vet ./...`、`go mod verify`。契约重生成无差异，前端 76/76、严格类型检查、生产构建和 HTTPS 浏览器复测通过。Debian 13.8 amd64 核对测试程序和 3 份样例的 SHA-256 后，在独立临时目录以低权限用户执行 API 包测试，23 项通过，0 项跳过。已删除远端测试目录。
- `ab9f17a` 在 Windows 通过 Go 全量测试、`go vet ./...`、`go mod verify` 和 `go test -count=1 -race ./internal/... ./cmd/... ./mobile`。账号编辑、写锁与取消重点用例连续通过 10 轮。前端 75/75、Vue 类型检查和生产构建通过，`go generate ./internal/contracts` 未改变提交的 TypeScript 模型。API、数据库结构和 UI 保持不变。
- `4f02843` 的持久浏览器回归使用 Chrome/Playwright 和真实 Go HTTPS 服务，10 个视口通过；Windows Go 全量连续两轮、账号包 race、vet、模块验证、前端测试/契约/构建均通过。随后 `312d2dd` 的账号创建补偿超时测试通过独立 20 轮及 race 5 轮。对应 Linux server CI 通过，最新提交工作流状态以 GitHub Actions 表格为准。
- Debian 13 amd64 在独立临时目录通过完整存储、API 和账号测试，元数据用例追加 10 轮通过。覆盖同名提交、版本溢出、批内连续编辑和撤权、审计失败后仅回滚对应请求、另一连接无法抢写。测试结束后删除远端 14 个临时文件及目录，共 180,309,252 字节。

- `378426a` 在 Windows 重新通过 `go test -count=1 ./...`、`go vet ./...`、`go test -count=1 -race ./internal/... ./cmd/... ./mobile` 和 `go mod verify`。前端 75 项、类型检查、生产构建通过，重新生成管理端契约没有差异。第三轮没有更改接口字段或界面。
- Windows 存储重点用例连续通过三轮。Debian 13 amd64 上完整存储包和 API 22 项均通过，无跳过。`TestMetadataBatchReadsCurrentRows` 验证重复修改、缺少目标、管理员自编辑、批内撤权和审计数量。`TestWALReadersAndCancelledWriter` 在两个 Store 之间验证预编译查询可见其他连接的提交，撤权后 16 个并发查询均返回未授权。
- 第三轮 [隔离容器测试](CONTAINERS.zh-CN.md#隔离容器验证) 在 Debian 13 amd64 临时最小镜像中通过。使用实际服务端、CLI 和入口脚本，模拟管理接口和 helper。同一容器中重启服务后签名种子保持不变，重复初始化管理员被拒绝。测试容器、镜像和远端临时文件已清理。
- `182ee9e` 在 Windows 执行 `go test -count=1 ./...`、`go vet ./...` 和 `go test -count=1 -race ./internal/... ./cmd/... ./mobile`，25 个有测试的包通过。分组写入专项连续通过 5 轮，写入和分页重点竞态连续通过 3 轮。并发回归发出 258 次请求，核对成功数、计数器与数据库行数均为 129。
- 前端 75/75 通过，Vue 严格类型检查和生产构建通过。Chrome 使用生产构建与本地模拟接口，在 390 和 1366 像素宽度检查概览、诊断、远控、设备与会话四页。8 个场景未发现横向溢出和脚本异常。另验证搜索与轮询并发、隐藏后恢复刷新。
- 第一轮原生 Release 构建和测试在 Windows 通过 30/30，在 Debian 13 x86-64 通过 25/25。后者另执行 11 个包的 Linux Go 测试。追加优化后重新编译 Linux amd64 测试程序，在同一台 Debian 主机复测 API 与存储，均通过。远端测试使用独立临时目录和低权限进程，验证结束后已移除临时目录。
- Windows 上 Python 工具测试通过 63 项。唯一跳过的 `InstallerTests.test_official_toolchain_style_relative_link_stays_inside_archive` 在 Debian 以低权限用户单独通过，合计覆盖 64 项。`verify-scripts.ps1`、`verify-remote.py`、Windows TLS 回环和证书钩子校验通过。安装验证只检查计划，未执行部署。
- Windows 合成视频通过软件回退路径完成 1280 × 720 的 H.264 编解码，生成 30 个编码包、解出 30 帧，耗时 223 ms。测量未包含真实采集、网络传输或显示，不能推算实机帧率和首帧延迟。
- Windows Release 便携版使用空站点配置，实测主程序及代理在可见和最小化状态下的处理器周期与内存。每种状态两轮各 60 秒，第二轮私有内存合计均为 4.98 MiB。恢复窗口后正常退出。详见 [空闲测量](PERFORMANCE_BASELINE.zh-CN.md#2026-12-13-windows-空闲客户端)。

## 2026-12-14 关键帧恢复回归

- Windows Release 完整构建和 CTest 31/31 通过；Debian 13.8 amd64 核对 `packages` 和 `apps/linux` 的源文件后构建，CTest 26/26 通过。另选原生测试复测全部通过。
- 复现并修复首次 `RETRY` 导致后续依赖帧丢失的问题。短暂繁忙时保留原包和时间戳，替换待处理帧时更新其时间戳，Apple 适配器用它区分迟到回执。只有恢复 IDR 成功送解并出队才增加恢复计数和重置节流。测试覆盖 2 秒参考帧缺口和 2.2 秒连续拥塞期限。详见[集成契约](INTEGRATION_CONTRACT.zh-CN.md#2026-12-14-关键帧恢复补充)。
- AMD RX 580 2048SP 曾在第 16 包返回缺少 SPS/PPS 的 IDR。补齐参数后，隔离桌面上 DXGI 采集关闭重开三轮通过，1280 × 720 每帧回读 3,686,400 字节。[硬件探针](../apps/windows/remote/README.md) `--gpu` 三轮均输出 30 包、解码 30 帧，请求前后各有一个完整 IDR，新解码器均能从恢复帧启动。耗时 1,474、1,480 和 1,496 ms，含主动帧间等待。软件路径 `--run` 耗时 207 ms，合成路径 `--check` 耗时 242 ms。三种模式均重复同一张图像，时间戳按 20 fps 生成，目标码率为 3 Mbps。
- Windows Media Foundation 软件编码器产生 30 帧动态合成序列，1280 × 720、30 fps、3.072 Mbps。第 0、15 帧均为完整 IDR。仅传输该合成序列到 Debian，由 [Linux 解码器](../apps/linux/src/decoder.cpp) 和 libavcodec 61.19.101 解出 30/30 帧，另建解码器从索引 15 解出 15/15 帧，BGRA 尺寸正确。未传输桌面图像，未测试完整双机会话。
- Windows 的 Go 全量测试、竞态检测、vet、模块校验和前端 75/75、类型检查、生产构建通过。重新生成契约没有差异。`verify-scripts.ps1` 通过，未部署。Python 工具 63 项通过，跳过的符号链接用例已在 Debian 单独通过。
- Windows TLS 测试在关闭服务时等待工作线程，向主线程报告处理失败。注入断言确认后台错误能使测试失败。完整回环连续两轮通过，另测慢速 VPN 请求期间的独立远控心跳耗时 13 ms。

## GitHub Actions 构建

管理端浏览器专项独立于平台打包。首次运行 [`3954ee2`](https://github.com/sck03/NetGo/actions/runs/49202561739) 和增加请求失败检查后的 [`61730e3`](https://github.com/sck03/NetGo/actions/runs/49204459260) 均通过，不计入下表的 39 次平台构建。

`4245249` 的七个平台构建全部通过。下表八个提交共触发 39 次构建，全部成功。`a237ee9` 与 `622902c` 仅相差两份英文 README，账号编辑和写锁复用的服务端构建证据记在 `622902c` 行。iOS 构建包含未签名设备版和模拟器版，真机交互和显示仍待验收。

| 2026-12-14 提交 | amd64 | arm64 |
| --- | --- | --- |
| `a95ce4c` 关键帧请求 | [Windows](https://github.com/sck03/NetGo/actions/runs/49164387336) · [Linux 桌面](https://github.com/sck03/NetGo/actions/runs/49164387242) | [Android](https://github.com/sck03/NetGo/actions/runs/49164387250) · [iOS](https://github.com/sck03/NetGo/actions/runs/49164387369) · [macOS](https://github.com/sck03/NetGo/actions/runs/49164387220) |
| `3fd39ed` 视频恢复 | [Windows](https://github.com/sck03/NetGo/actions/runs/49179335162) · [Linux 桌面](https://github.com/sck03/NetGo/actions/runs/49179335159) | [Android](https://github.com/sck03/NetGo/actions/runs/49179335286) · [iOS](https://github.com/sck03/NetGo/actions/runs/49179335145) · [macOS](https://github.com/sck03/NetGo/actions/runs/49179335232) |
| `282f9e6` TLS 测试 | [Windows](https://github.com/sck03/NetGo/actions/runs/49179759934) · [Linux 桌面](https://github.com/sck03/NetGo/actions/runs/49179759912) | [Android](https://github.com/sck03/NetGo/actions/runs/49179759750) · [iOS](https://github.com/sck03/NetGo/actions/runs/49179759822) · [macOS](https://github.com/sck03/NetGo/actions/runs/49179759746) |
| `2f7f83f` 采集调度 | [Windows](https://github.com/sck03/NetGo/actions/runs/49190672052) · [Linux 桌面](https://github.com/sck03/NetGo/actions/runs/49190672053) | [Android](https://github.com/sck03/NetGo/actions/runs/49190672119) · [iOS](https://github.com/sck03/NetGo/actions/runs/49190672066) · [macOS](https://github.com/sck03/NetGo/actions/runs/49190672108) |
| `622902c` 含账号编辑优化 | [Windows](https://github.com/sck03/NetGo/actions/runs/49191831854) · [Linux 桌面](https://github.com/sck03/NetGo/actions/runs/49191831770) · [Linux 服务端](https://github.com/sck03/NetGo/actions/runs/49191831841) | [Android](https://github.com/sck03/NetGo/actions/runs/49191831802) · [iOS](https://github.com/sck03/NetGo/actions/runs/49191831809) · [macOS](https://github.com/sck03/NetGo/actions/runs/49191831829) |
| `4f02843` 窄屏布局 | [Linux 服务端](https://github.com/sck03/NetGo/actions/runs/49193992005) | — |
| `312d2dd` 账号补偿超时回归 | [Linux 桌面](https://github.com/sck03/NetGo/actions/runs/49195416968) · [Linux 服务端](https://github.com/sck03/NetGo/actions/runs/49195417043) | [Android](https://github.com/sck03/NetGo/actions/runs/49195416987) · [iOS](https://github.com/sck03/NetGo/actions/runs/49195417117) · [macOS](https://github.com/sck03/NetGo/actions/runs/49195417029) |
| `4245249` 管理路由契约 | [Windows](https://github.com/sck03/NetGo/actions/runs/49199671914) · [Linux 桌面](https://github.com/sck03/NetGo/actions/runs/49199671884) · [Linux 服务端](https://github.com/sck03/NetGo/actions/runs/49199671840) · [VPS 辅助节点](https://github.com/sck03/NetGo/actions/runs/49199671945) | [Android](https://github.com/sck03/NetGo/actions/runs/49199671905) · [iOS](https://github.com/sck03/NetGo/actions/runs/49199671855) · [macOS](https://github.com/sck03/NetGo/actions/runs/49199671867) |

第四轮[源码 `ab9f17a`](https://github.com/sck03/NetGo/commit/ab9f17a880c162cab81837902fa30ca552ec5a7b) 触发的七项工作流均通过。Windows 客户端的路径过滤未匹配本轮改动，其本地测试结果见[验证范围](#验证范围)。

| 架构 | 第四轮运行记录 |
| --- | --- |
| amd64 | [Linux 桌面](https://github.com/sck03/NetGo/actions/runs/49124747551) · [Linux 服务端](https://github.com/sck03/NetGo/actions/runs/49124747463) · [VPS 辅助节点](https://github.com/sck03/NetGo/actions/runs/49124747610) |
| arm64 | [Android](https://github.com/sck03/NetGo/actions/runs/49124747554) · [iOS](https://github.com/sck03/NetGo/actions/runs/49124747505) · [macOS](https://github.com/sck03/NetGo/actions/runs/49124747596) |
| amd64 和 arm64 | [容器服务端](https://github.com/sck03/NetGo/actions/runs/49124747508) |

`cc66c77` 已开启容器相关改动的自动验证，[首次双架构构建](https://github.com/sck03/NetGo/actions/runs/49121713985) 通过。第四轮两个架构均通过[扩充后的回归测试](CONTAINERS.zh-CN.md#隔离容器验证)。GHCR 发布需要手动勾选，本轮跳过了 `publish` 任务。

第三轮[源码 `378426a`](https://github.com/sck03/NetGo/commit/378426a43e9a4b4ed911144e5445d47b8e3f80b5) 触发以下五项构建，均通过。Windows 和 VPS 的工作流路径过滤未匹配第二、三轮改动。

| 架构 | 第三轮通过的构建及运行记录 |
| --- | --- |
| amd64 | [Linux 桌面](https://github.com/sck03/NetGo/actions/runs/49116046170) · [Linux 服务端](https://github.com/sck03/NetGo/actions/runs/49116046121) |
| arm64 | [Android](https://github.com/sck03/NetGo/actions/runs/49116046136) · [iOS](https://github.com/sck03/NetGo/actions/runs/49116046129) · [macOS](https://github.com/sck03/NetGo/actions/runs/49116046124) |

第二轮[源码 `182ee9e`](https://github.com/sck03/NetGo/commit/182ee9ea02ef99e7f48305bb7ce70b762dcfa11b) 触发以下五项构建，均通过。

| 架构 | 追加优化通过的构建及运行记录 |
| --- | --- |
| amd64 | [Linux 桌面](https://github.com/sck03/NetGo/actions/runs/49108139926) · [Linux 服务端](https://github.com/sck03/NetGo/actions/runs/49108139905) |
| arm64 | [Android](https://github.com/sck03/NetGo/actions/runs/49108139929) · [iOS](https://github.com/sck03/NetGo/actions/runs/49108139976) · [macOS](https://github.com/sck03/NetGo/actions/runs/49108140005) |

第一轮[源码 `c97b881`](https://github.com/sck03/NetGo/commit/c97b8810d77fc67977649715284271ac6d66b32d) 的七项构建均通过。

| 架构 | 通过的构建及运行记录 |
| --- | --- |
| amd64 | [Windows 客户端](https://github.com/sck03/NetGo/actions/runs/49098567386) · [Linux 桌面](https://github.com/sck03/NetGo/actions/runs/49098567373) · [Linux 服务端](https://github.com/sck03/NetGo/actions/runs/49098567349) · [VPS 辅助节点](https://github.com/sck03/NetGo/actions/runs/49098567335) |
| arm64 | [Android](https://github.com/sck03/NetGo/actions/runs/49098567311) · [iOS](https://github.com/sck03/NetGo/actions/runs/49098567330) · [macOS](https://github.com/sck03/NetGo/actions/runs/49098567370) |

## 本地磁盘整理

工作区未发现旧部署数据库。保留源码、嵌入页面、开发工具、Go 模块、`node_modules` 和三份各 97 字节的主机公钥记录。下列数字分轮统计，重建后再次删除的缓存只计入各自轮次。文件存储按 `GetCompressedFileSizeW` 汇总，包含开发工具、依赖与 Git 数据，未计算目录和 NTFS 元数据。整盘可用空间还受项目以外的写入影响。

按 `git ls-tree -rl` 汇总版本内所有文件的未压缩字节，`639a9a6` 为 3,483,423 字节，`4245249` 为 3,654,099 字节，增加 170,676 字节。测试增加 69,454 字节，文档增加 54,346 字节，其余文件增加 46,876 字节。工作区缩减主要来自清除临时产物和压缩本地依赖。发行包大小需按平台单独测量。

2026-12-14 路由契约复测后，删除本地 Go 编译缓存、Node 编译缓存、npm 日志与检查标记以及本次交叉编译的 Debian API 测试程序，共 10,418 个文件、852,220,651 逻辑字节（812.74 MiB）。保留 Go 缓存说明和维护时间戳。复点时工作区有 40,219 个文件，逻辑大小 1,096,224,870 字节（约 1.02 GiB），文件存储 777,053,162 字节（约 741.06 MiB）。Debian 的独立 API 测试目录已移除。

2026-12-14 采集调度、账号补偿和浏览器测试后，删除本地 12,098 个文件、1,219,016,223 逻辑字节（约 1,162.54 MiB），包括原生测试程序、临时数据库、截图、日志与可重建缓存。当时复点为 40,200 个文件，逻辑大小 1,096,205,944 字节，文件存储 777,034,236 字节（约 741.04 MiB）。

2026-12-14 早先的关键帧恢复回归结束后，删除本地 8,809 个文件，合计 817,091,973 字节，约 779.24 MiB。包括 Windows 原生构建、视频测试程序、临时脚本、日志和 Go、Python、npm、Node 缓存。前后清点的工作区文件存储从 1,593,924,769 降至 776,832,796 字节，约 0.72 GiB。剩余逻辑大小约 1.02 GiB。该阶段另在 Debian 删除 1,098 个临时测试文件，共 37,477,713 逻辑字节，未计入本地数字。

清理后按逻辑大小统计，`.tools` 约 542.72 MiB，`.cache/toolchain/go` 约 416.86 MiB，`node_modules` 约 77.29 MiB。三者均为本地构建工具和依赖，不随 Git 提交。

2026-12-14 早先归档的 173 个原生构建文件和 9 个差异文件共 160,782,304 逻辑字节。其隔离目录 `.cache/manual-cleanup/20261214-refactor/` 在本轮清点前已不存在，未计入本轮删除量。

第四轮删除 11,846 个文件，合计 1,182,204,389 字节，约 1.10 GiB。Go 编译缓存占 994,604,923 字节，其余为 Linux 测试程序、临时基准、日志及 Node 和 Python 缓存。隔离文件经 SHA-256 清单核验后已全部删除。清点时文件存储从 1,958,695,918 降至 776,491,529 字节，约 0.72 GiB，逻辑大小约 1.02 GiB。

第三轮测试完成后，删除 13,833 个文件，共 1,425,293,106 逻辑字节，约 1.33 GiB。包括 Go 编译缓存、npm 日志、Python 和 Node 缓存、临时测试脚本、基准和容器测试程序。对 152 个较大的 OpenSSL 源文件启用 NTFS 压缩，文件存储减少 16,338,238 字节，约 15.58 MiB。逐文件核对 SHA-256 和原有属性，依赖仓库无源码差异。该次清点前后文件存储从 2,217,982,902 降至 776,351,558 字节，整理后逻辑大小约 1.02 GiB，文件存储约 0.72 GiB。

随后补测 Windows 桌面空闲资源，新生成的 100 个构建和测量文件已全部删除，共 53,412,532 逻辑字节。这批临时文件在上述清点之后生成，未计入清点前后的净变化。

第二轮已删除 Go、npm、Python 和 Node 缓存、14 个测试程序、8 张截图、测试日志和临时脚本等共 12,208 个文件，合计 1,306,731,451 逻辑字节。另对 565 个较大的只读 Go 依赖文件使用 NTFS 压缩，文件存储减少约 148.25 MiB。逐文件 SHA-256、只读属性和 `go mod verify` 离线校验通过。当时整理后的工作区文件存储约 0.74 GiB。更早的隔离目录在第二轮清点前已不存在。

## 2026-12-04 历史记录

<details>
<summary>展开上一轮的工作流、行为与清理记录</summary>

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

当时已将 `node_modules` 和前轮测试构建移入 `.cache/manual-cleanup/20261204-refactor/`。扫描到的数据库为依赖测试样本，未发现实际部署数据库。该隔离目录在 2026-12-13 第二轮清点前已不存在，当前保留内容见[本地磁盘整理](#本地磁盘整理)。

</details>
