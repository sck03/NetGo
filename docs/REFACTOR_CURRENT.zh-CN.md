# NetGo 重构与验证 · 更新至 2026-12-14

当前版本为 0.3.0-dev，API v2、schema 10。以 `639a9a6` 为基线，前四轮源码依次为 `c97b881`、`182ee9e`、`378426a` 和 `ab9f17a`。2026-12-14 的 `a95ce4c` 将主机 C ABI 升为 4，新增可选关键帧请求回调，查看器 C ABI 保持 3。`3fd39ed` 修复解码重试和硬件恢复帧，`282f9e6` 修正 TLS 测试的错误传播。下表分列已验证的行为和待验收的目标。测试结束后未保留运行中的测试服务。

## 13 项核对

| 项目 | 本次改动与验证 | 尚需验证 |
| --- | --- | --- |
| 1 架构与稳定性 | 保持服务端决策、存储事务、平台桥接和共享会话分层。计数、查询、输入回执、视频反馈各有独立实现和测试 | 生产规模的资源曲线 |
| 2 项目测试 | Go 有测试的 25 个包、竞态检测、vet 和前端 75 项通过。Python 工具测试跨平台覆盖 64 项。Debian 13 复测 API、账号和存储包 | 各平台安装和跨设备联调 |
| 3 七项缺陷 | 下表记录每个修复及覆盖范围 | Apple、Android 实机交互 |
| 4 前后端一致性 | 设备与会话分别请求 `admin/devices` 和 `admin/sessions`。以 51 台设备验证跨页和会话独立性。诊断补齐设备计数、磁盘与网络状态，远控补齐主机能力变更、历史权限和时长。Go 再次生成 Web 类型时内容一致 | 各平台 SDK 的实际计数 |
| 5 服务端性能 | 短写每批最多 64 项，慢提交后在事务外最多等 8 ms。改名只更新目标行并追加审计，同名不改写。按含管理员复核和审计的相同负载，Debian 每次混合操作的分配从 289 次降至 252 次，分配字节减少约 17.1% | 机械盘 50 并发 P95 未稳定低于 150 ms |
| 6 客户端资源 | 五处网页轮询在隐藏时暂停，恢复时立即刷新。Windows 未连接时，最小化窗口的主程序及代理合计处理器周期比可见时少 78.4%。Linux 非活动空闲窗口 5 秒刷新。Android 复用未变状态 | 已连接和后台共享、其他桌面平台、长期空闲 CPU 低于 1% |
| 7 远控对照 | 参考 [kuku-remote 对照版本](https://github.com/kukuvm/kuku-remote/tree/5c7b137423c2ebd1bbda5b9f14ff15c2095e3f4b)。解码器短暂繁忙时按原时间戳重试，持续积压时限速请求完整 IDR。在一台 AMD 主机上验证独立解码恢复帧和在线调节码率 | 其他驱动、真实弱网与跨平台网络自适应 |
| 8 模块化 | Web 请求、分页、轮询、搜索和展示分别由 `adminAPI`、`LatestQuery.page`、`visiblePoll`、`useChoicePage` 和 `DiagnosticMetrics` 管理。`writeBatch` 复用事务内 SQL，`AdvanceEditRevision` 统一账号版本规则。视频重试、收包和节流各自独立，编解码两端共用 Annex B 解析器，Windows 软硬编码共用控制接口 | 桌面主窗口仍承担部分平台调度 |
| 9 无效代码与数据 | 设备列表仅返回展示与清理字段，移除旧设备分区和未使用的分页参数。账号没有关联资源时跳过资源查询。远控拆分主机摘要、活动会话与历史，补齐 ping 回显 | 仍由原生端消费的接口已保留 |
| 10 版本策略 | 同版本构建。未引入旧 API、旧数据库迁移或重复实现。锁定的 NetBird `6d4814d` 上 37 个文件通过补丁检查 | 需按平台成套发布 |
| 11 集成 | Windows 原生 CTest 30/30、Debian 25/25 通过。Windows 编码的合成序列由 Debian 从头和中途分别解出 30/30、15/15 帧。amd64 和 arm64 镜像通过隔离启动、网页、CLI、模拟网关断连恢复及重启检查 | 真实网关与宿主网络、升级回滚、双机远控、弱网、网络切换与睡眠恢复。A01–A33、I01–I10 未全部验收 |
| 12 性能目标 | JS gzip 49.99 kB。50 并发含审计磁盘混合基准每轮 5,000 次，Windows 三轮 P95 为 19.95–23.97 ms，Debian 机械盘六轮为 170.4–300.2 ms。Windows 动态画面本机解码约 27.8–27.9 和 32.1–32.2 帧/秒。见[完整测试条件](PERFORMANCE_BASELINE.zh-CN.md) | 端到端首帧低于 2 秒、稳定显示 30/60 FPS、远控 8 小时、服务端 72 小时未验收 |
| 13 交付与清理 | 集成契约、平台说明和基准已同步。本轮自动删除本地 8,809 个文件和 Debian 临时测试文件 1,098 个。本地文件存储约 0.72 GiB。本地和远端仅保留 `main` | 继续构建会再生成所需缓存 |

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

## 远控对照范围

按 `5c7b137` 的源码核对三个行为。未在相同硬件和网络下运行两个产品，无法给出性能排名。

| 对照项 | kuku-remote | NetGo 已验证范围 |
| --- | --- | --- |
| 解码积压 | [H.264 解码器](https://github.com/kukuvm/kuku-remote/blob/5c7b137423c2ebd1bbda5b9f14ff15c2095e3f4b/src/utils/h264Decoder.ts#L896-L1004) 统计队列并限制主动请求关键帧的频率 | [VideoInbox](../packages/remote-client/include/remote_video_flow.hpp) 最多保留 16 包、8 MiB。等待 100 ms、积压 4 包或出现缺口时以 NGR2 kind 15 请求关键帧。查看端在同一恢复期内按 750 ms 节流，主机按 250 ms 节流 |
| 采集节奏 | [Windows 主机](https://github.com/kukuvm/kuku-remote/blob/5c7b137423c2ebd1bbda5b9f14ff15c2095e3f4b/src-tauri/src/desktop_host_windows.rs#L8076-L8110) 按目标帧率和屏幕刷新率调整采集间隔 | [CapturePacing](../packages/remote-client/include/remote_video_profile.hpp) 在连续错过采集期限后降档，持续正常后逐级恢复。独立调用 AMD 编码器降低和恢复目标码率时，平均包大小随之变化，见[动态画面测量](PERFORMANCE_BASELINE.zh-CN.md#2026-12-14-windows-动态画面与码率) |
| 会话指标 | [远控界面](https://github.com/kukuvm/kuku-remote/blob/5c7b137423c2ebd1bbda5b9f14ff15c2095e3f4b/src/components/RemoteStageView.tsx#L3357-L3450) 显示 RTT、FPS 和传输信息 | 共享查看器每 2 秒生成 `video.stats`，Windows、Linux、Apple 和 Android 均有显示入口。FPS 统计解码器接受的帧数，实际显示帧率需另测 |

## 验证范围

- `ab9f17a` 在 Windows 通过 Go 全量测试、`go vet ./...`、`go mod verify` 和 `go test -count=1 -race ./internal/... ./cmd/... ./mobile`。账号编辑、写锁与取消重点用例连续通过 10 轮。前端 75/75、Vue 类型检查和生产构建通过，`go generate ./internal/contracts` 未改变提交的 TypeScript 模型。API、数据库结构和 UI 保持不变。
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

- Windows Release 完整构建和 CTest 30/30 通过，耗时 24.61 秒。另选 7 项原生测试各复测两次，全部通过。Debian 13.8 amd64 核对 `packages` 和 `apps/linux` 的 118 个源文件后构建，CTest 25/25 通过，耗时 25.20 秒。
- 复现并修复首次 `RETRY` 导致后续依赖帧丢失的问题。短暂繁忙时保留原包和时间戳，替换待处理帧时更新其时间戳，Apple 适配器用它区分迟到回执。只有恢复 IDR 成功送解并出队才增加恢复计数和重置节流。测试覆盖 2 秒参考帧缺口和 2.2 秒连续拥塞期限。详见[集成契约](INTEGRATION_CONTRACT.zh-CN.md#2026-12-14-关键帧恢复补充)。
- AMD RX 580 2048SP 曾在第 16 包返回缺少 SPS/PPS 的 IDR。补齐参数后，隔离桌面上 DXGI 采集关闭重开三轮通过，1280 × 720 每帧回读 3,686,400 字节。[硬件探针](../apps/windows/remote/README.md) `--gpu` 三轮均输出 30 包、解码 30 帧，请求前后各有一个完整 IDR，新解码器均能从恢复帧启动。耗时 1,474、1,480 和 1,496 ms，含主动帧间等待。软件路径 `--run` 耗时 207 ms，合成路径 `--check` 耗时 242 ms。三种模式均重复同一张图像，时间戳按 20 fps 生成，目标码率为 3 Mbps。
- Windows Media Foundation 软件编码器产生 30 帧动态合成序列，1280 × 720、30 fps、3.072 Mbps。第 0、15 帧均为完整 IDR。仅传输该合成序列到 Debian，由 [Linux 解码器](../apps/linux/src/decoder.cpp) 和 libavcodec 61.19.101 解出 30/30 帧，另建解码器从索引 15 解出 15/15 帧，BGRA 尺寸正确。未传输桌面图像，未测试完整双机会话。
- Windows 的 Go 全量测试、竞态检测、vet、模块校验和前端 75/75、类型检查、生产构建通过。重新生成契约没有差异。`verify-scripts.ps1` 通过，未部署。Python 工具 63 项通过，跳过的符号链接用例已在 Debian 单独通过。
- Windows TLS 测试在关闭服务时等待工作线程，向主线程报告处理失败。注入断言确认后台错误能使测试失败。完整回环连续两轮通过，另测慢速 VPN 请求期间的独立远控心跳耗时 13 ms。

## GitHub Actions 构建

2026-12-14 三次提交各触发五个平台的客户端构建，15 次全部成功。iOS 构建包含未签名设备版和模拟器版。构建结果不覆盖移动设备上的交互和显示。

| 2026-12-14 提交 | amd64 | arm64 |
| --- | --- | --- |
| `a95ce4c` 关键帧请求 | [Windows](https://github.com/sck03/NetGo/actions/runs/49164387336) · [Linux 桌面](https://github.com/sck03/NetGo/actions/runs/49164387242) | [Android](https://github.com/sck03/NetGo/actions/runs/49164387250) · [iOS](https://github.com/sck03/NetGo/actions/runs/49164387369) · [macOS](https://github.com/sck03/NetGo/actions/runs/49164387220) |
| `3fd39ed` 视频恢复 | [Windows](https://github.com/sck03/NetGo/actions/runs/49179335162) · [Linux 桌面](https://github.com/sck03/NetGo/actions/runs/49179335159) | [Android](https://github.com/sck03/NetGo/actions/runs/49179335286) · [iOS](https://github.com/sck03/NetGo/actions/runs/49179335145) · [macOS](https://github.com/sck03/NetGo/actions/runs/49179335232) |
| `282f9e6` TLS 测试 | [Windows](https://github.com/sck03/NetGo/actions/runs/49179759934) · [Linux 桌面](https://github.com/sck03/NetGo/actions/runs/49179759912) | [Android](https://github.com/sck03/NetGo/actions/runs/49179759750) · [iOS](https://github.com/sck03/NetGo/actions/runs/49179759822) · [macOS](https://github.com/sck03/NetGo/actions/runs/49179759746) |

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

2026-12-14 回归结束后，自动删除本地 8,809 个文件，合计 817,091,973 字节，约 779.24 MiB。包括 Windows 原生构建、视频测试程序、临时脚本、日志和 Go、Python、npm、Node 缓存。前后清点的工作区文件存储从 1,593,924,769 降至 776,832,796 字节，约 0.72 GiB。剩余逻辑大小约 1.02 GiB。另在 Debian 删除 1,098 个临时测试文件，共 37,477,713 逻辑字节，未计入本地数字。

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
