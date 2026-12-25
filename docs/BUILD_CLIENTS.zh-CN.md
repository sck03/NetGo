# 各平台构建与 Releases 发布

## Windows 仅构建独立远程桌面

在项目根目录运行（按本机工具链路径修改参数）：

```powershell
. ./scripts/project-environment.ps1
./scripts/build-native.ps1 -RemoteOnly -Toolchain 'D:\msys64\ucrt64' -Python (Get-Command python).Source
```

只构建 `netgo-direct` 和直连、设备授权、公共持久身份、窗口绘制四项测试，准备依赖时跳过 Wintun，不下载或构建 NetBird。使用同一套 OpenSSL、JSON、原生媒体库及 UI，不链接 VPN 连接目标 `netgo-connection`。产物在 `dist/remote-windows-amd64`，包含 `NetGoRemote.exe`、版本化 ZIP、`SHA256SUMS`。重新打包已有 EXE 用 `python -B scripts/package-windows-client.py --remote-only`，不能代替重新编译和测试。

`prepare-native.ps1` 将 OpenSSL 许可证与静态库一起保存在 `.tools/openssl-native`。固定版本、头文件、静态库及许可证齐全时，重新构建独立包无需保留 OpenSSL 源码检出。完整客户端仍需校验 NetBird 和 Dex 的固定源码及补丁，清理对应缓存后首次打包可能需要联网。

完整 Windows 工作流额外构建安装版与绿色版，发布暂存要求三种包齐全。直连 ZIP 只含独立 EXE、操作说明、第三方通知、OpenSSL 许可及包内摘要；暂存还要核对内部摘要和 EXE 与构建结果一致。独立 EXE 预算 8 MiB，完整 EXE 预算 10 MiB；均检查 PE 依赖，预算不包含 VPN 引擎或安装器。

## Linux 仅构建独立远程桌面

在 Linux amd64 项目根目录运行 `bash scripts/build-linux-client.sh --remote-only`。原生依赖已准备时可直接运行 `bash scripts/build-linux-native.sh --remote-only`。只构建 `netgo-remote` 与直连回归，不构建 NetBird、VPN 服务或驱动；共用 GTK、媒体和远控核心。配置和交换目录与完整客户端分开。

产物为 `dist/remote-linux-amd64/` 和 `dist/NetGo-<版本>-remote-linux-amd64.tar.gz`。完整 Linux 工作流同时保留两个桌面入口的窗口启停检查，并将独立归档加入发布清单。发布暂存核对固定文件清单、包内摘要和构建程序，构建成功不等于发布或实机验收。

Debian 13 的 X11 被控端需要 GStreamer 的 `ximagesrc`、`h264parse` 和至少一个可用 H.264 编码器。软件回退需要 `x264enc`；运行包通常包括 `gstreamer1.0-plugins-base`、`gstreamer1.0-plugins-good`、`gstreamer1.0-plugins-bad`、`gstreamer1.0-plugins-ugly` 及其运行库依赖。可安装 `gstreamer1.0-tools` 后逐项用 `gst-inspect-1.0` 检查；仅有开发头文件不能证明插件可用。Wayland 另需 PipeWire 和匹配的桌面门户后端，详见 [Linux 说明](../apps/linux/README.md)。

## 2026-12-04 构建可靠性

macOS 独立远控使用 `python3 -B scripts/build-macos-client.py --remote-only --arch arm64`（Intel 使用 `x86_64`）。只构建原生远控核心和 `NetGoRemote.app`，不构建或启动 Go 连接服务、NetBird 或网络安装器。产物在 `dist/remote-macos-<架构>`；完整 macOS 构建同时生成两个 App。两个程序使用不同的身份、设置和交换目录，切换程序时重新核对设备码及授权。发布暂存检查独立包摘要、构建程序和缺少 VPN 组件；实机权限与签名仍须另验。

Android 在原生编译前运行 Gradle 配置预检；日志保存在 `.cache/build-logs/android/`，配置失败也会上传。Compose 直接解析锁定的 compiler implementation，只有明确的下载超时/连接重置/429/502/503/504 才有最多三次尝试；其他配置、源码、版本错误立即失败。

Android/Apple OpenSSL 回执 `.netgo-build.json` 包含源码/架构/工具链/SDK/选项与输出哈希，旧库存在不代表缓存可用。输入变化使用独立构建目录；缺失或损坏产物重建。Linux root IPC 测试使用项目 TMPDIR 下短名称目录，以避免 Unix socket 路径超限。


当前修复的构建和全量自动验证范围见 [当前重构记录](REFACTOR_CURRENT.zh-CN.md)。共享管理页 DTO 使用 `npm run contracts`（等价于 `go generate ./internal/contracts`）生成；修改 Go 模型后更新已提交的 `packages/ui/models.generated.ts`，并运行 `go test ./internal/contracts` 与 `npm run build`。仅构建 Web 不要求现场生成，因为生成文件已入库。

## 管理网页开发

使用锁定工具链安装依赖后，开发代理需要明确的站点来源。后端 HTTP 服务保持监听 `127.0.0.1:8081`，将 `NETGO_SITE_ORIGIN` 设为后端 `Site.Origin` 对应的规范 HTTPS 来源（域名小写，默认 443 省略，无末尾斜杠）：

```powershell
. ./scripts/project-environment.ps1
npm ci
$env:NETGO_SITE_ORIGIN = 'https://site.example:10443'
npm run dev
```

代理只将本地开发页面自身的 Origin 映射为上述来源，不改写外部网页来源，也不关闭服务端来源校验。生产构建 `npm run build` 不需要此变量；构建产物位于 `internal/webui/dist`，Go 编译嵌入该目录，推送源码后 CI 会重新构建。

## 本地测试与缓存位置

本机项目位于 `E:\NetGo`。测试数据、临时数据库、测试程序、探针、日志、截图和新下载的开发工具都放在项目内，不写入 C 盘系统临时目录。Windows 下单次命令统一从以下入口运行；参数直接传给目标程序，只执行指定检查：

```powershell
./scripts/run-local.ps1 go test ./internal/model
./scripts/run-local.ps1 node --test tests/frontend/errors.test.mjs
./scripts/run-local.ps1 python -B -m unittest discover -s tests/tools -p test_archive.py
```

该入口从项目根运行命令，优先使用已准备好的项目内工具链，并将 `TEMP`、`TMP`、`TMPDIR`、Go、npm、pip、Python 字节码、Gradle 和 Android 用户缓存统一到 `.cache/toolchain/`，Go 安装工具放入 `.tools/bin/`。退出后恢复调用进程的环境和当前目录，不修改用户或系统环境变量。连续手动操作也可先执行 `. ./scripts/project-environment.ps1`；每个新终端都需要执行一次。不要绕过该环境直接使用操作系统的默认临时目录。

临时测试源码、测试程序与日志使用 `.cache/tests/<任务名>/`，截图也显式输出到该目录；依赖工具使用 `.tools/`。这两个根目录已被 Git 忽略。已安装的共享 Python、编译器等可以照常调用，生成的数据仍受上述项目内路径约束。手动清理暂存目录使用 `.cache/manual-cleanup/`，避免把待删除文件重新散落到项目外。

## 工作区清理

共享原生的 OwnedWorker、CommandWorker 和 inventory 测试使用不受 `NDEBUG` 影响的检查，Release 构建也实际执行任务提交、退出和容量恢复；这三个 CTest 目标设置十秒超时。不要把带副作用的测试操作放入标准 `assert`。

清理允许清单包含 `.cache/review`、当前 audit/refactor 构建产物及 refactor-YYYYMMDD 目录；`-IncludeTestData` 还包含审查探针和文本日志，`-IncludeToolchains` 包含审查使用的 Go/Node 及已下载 OpenSSL 源码，但 OpenSSL 存在未提交工作时拒绝删除。源码、可恢复用户配置和当前嵌入式 Web 页面不随构建缓存删除。清理上游源码副本前，先用 `prepare-upstream.py` 完整核对锁定提交、补丁、replacement 和额外文件。

Windows 项目根目录可运行 `scripts/clean-workspace.ps1` 预览，追加 `-Apply` 执行。默认清除可重建的依赖与构建缓存；`-GoCachesOnly` 只清 Go 编译和模块缓存；`-ReviewedOutputsOnly` 清本次审查过的一次性原生构建、带时间戳的验证目录、锁定上游源码副本和 npm/Node/Python 缓存。精确范围模式会保留当前 `dist`、`.tools` 和验收采样记录，且不能与其他清理选项组合。`-IncludeTestData` 增加安装器实验样例和旧清理统计；`-IncludeSDK` 增加 Android NDK、平台和构建工具，保留命令行管理器和许可。`-IncludeToolchains` 进一步移除项目内 Go、版本化 Node、完整 Android SDK，以及可重新下载的原生 JSON/OpenSSL/Wintun 依赖。脚本会检查路径归属、目录联接、受 Git 跟踪文件和使用中的构建进程。

手动清理时按 `AGENTS.md` 约定，先预览，再将核对过的文件移到 `.cache/manual-cleanup/`，不执行 `-Apply`。明确要求自动清理时，单独核对本次生成的可再生文件。保留正在使用的工具链、运行引擎、身份、站点配置、业务数据库、签名文件和嵌入服务器的当前 Web 页面。不要把安装目录或运行数据放入工具链目录。

若清理了开发依赖，先按 `upstream/versions.lock.json` 准备所需 Go/Node，再用 `./scripts/run-local.ps1 npm ci` 恢复 Web 依赖。原生和 Android 构建脚本会重新下载相关依赖，需可用网络。已清除 AAR 时不要使用 `--skip-bind`。

脚本不会跨目录联接清理外部内容，`-SkipLinked` 可跳过这些入口。旧审查副本若位于系统临时目录，须先确认没有运行中的构建或服务、没有独有 Git 工作、没有有效站点数据，再按明确的目录清单删除；先移除依赖联接本身，不能沿链接递归删除未知目录。不要按 `*.db` 或截图扩展名全盘清理。

macOS 构建脚本在原生构建前运行独立的连接协调器回归，覆盖取消已排队的自动恢复、安装提示不阻塞断开、断开先于随后重连。Windows 开发机不能执行这项 Swift/macOS 检查；以 macOS runner 的输出为准。

原有七个客户端/节点工作流保持独立。Container server 在 `main` 的容器构建、部署、测试或版本锁文件变更时自动验证两种架构。到 GitHub Actions 选择目标工作流，点击 **Run workflow** 后可以填写版本、架构和发布选项。

七个平台的构建参数见下表，定义以 `main` 上的工作流文件为准。独立的 [Admin console browser regression](../.github/workflows/test-admin-console.yml) 仅做验证，手动运行时只需选择分支，没有架构或发布选项。它先构建生产页面，再通过回环 HTTPS 测试 Go 内嵌的管理端。[本地复测命令和覆盖范围](REFACTOR_CURRENT.zh-CN.md#管理端长字段溢出回归)。

## 手动运行参数

| 参数 | 用途 | 默认行为 |
| --- | --- | --- |
| version | 程序及安装包版本，例如 `0.3.1`、`0.3.1-rc.1`；不加 `v` | 留空读取仓库根目录 VERSION，当前为 0.3.0-dev |
| architecture | 选择该平台已支持的架构 | 见下表 |
| publish | 构建和验证成功后上传到 Releases | false：只构建并保留 Actions 产物 |
| release_type | draft 草稿、prerelease 预发布、stable 正式版本 | prerelease |
| Android version_code | APK versionCode，发布更新时应递增 | 1 |
| Apple build_number | macOS/iOS Bundle 构建号 | 1 |
| iOS sdk | both、iphoneos 设备版、iphonesimulator 模拟器版 | both |

版本会传给程序内版本信息、Windows 文件属性、Android versionName、Apple Bundle 信息和包名。Apple 标准版本字段使用数字部分，NetGoBuildVersion 保留完整版本及预发布后缀。API v2/schema 10 与发行版本号分别管理。

Windows 安装登记的 DisplayVersion 读取经校验的 netgo-maintenance.exe ProductVersion；服务端打包器从 Go 模型获取 protocol/schema。共享 scripts 或安装入口变化会触发平台构建；iOS 构建先执行请求队列生命周期测试。

自动 push 构建使用 VERSION 文件的版本，**不发布 Releases**。只有手动运行且勾选 publish 才进入具有 `contents: write` 权限的发布任务。失败的构建不进入发布。

LAN 服务端和 VPS 支持 `amd64` 与 `arm64`（64 位 ARM，不包括 armv7）。两种架构均原生构建并执行检查，ARM 使用 `ubuntu-24.04-arm` + Debian 13；本地 ARM 主机可运行 `bash scripts/build-linux-server.sh --arch arm64` 或 `bash scripts/build-vps.sh --arch arm64`。CGO／SQLite 及上游程序跟随原生架构，拒绝在 x86 上把产物改名为 ARM 包。包名、目录、发行元数据、下载入口和 ELF 校验保持一致。

## 架构与独立入口

| 目标 | 手动可选架构 | 构建脚本 | 工作流 |
| --- | --- | --- | --- |
| Windows | amd64 | scripts/build-windows-client.ps1 | [Windows client](https://github.com/sck03/NetGo/actions/workflows/build-windows-client.yml) |
| Linux 桌面 | amd64 | scripts/build-linux-client.sh | [Linux desktop client](https://github.com/sck03/NetGo/actions/workflows/build-linux-client.yml) |
| Debian 服务端 | amd64 / arm64 | scripts/build-linux-server.sh | [Linux server](https://github.com/sck03/NetGo/actions/workflows/build-linux-server.yml) |
| VPS 辅助节点 | amd64 / arm64 | scripts/build-vps.sh | [VPS auxiliary node](https://github.com/sck03/NetGo/actions/workflows/build-vps.yml) |
| Android | arm64（arm64-v8a） | scripts/build-android-client.py | [Android client](https://github.com/sck03/NetGo/actions/workflows/build-android-client.yml) |
| macOS | arm64、x86_64 | scripts/build-macos-client.py | [macOS client](https://github.com/sck03/NetGo/actions/workflows/build-macos-client.yml) |
| iOS/iPadOS | arm64；设备/模拟器分别构建 | scripts/build-ios-client.py | [iOS client](https://github.com/sck03/NetGo/actions/workflows/build-ios-client.yml) |

架构会在构建开始前校验。Windows 和 Linux 桌面当前只支持 amd64，LAN/VPS 节点支持 amd64 / arm64，Android 当前只支持 arm64；其他架构应先完成实现与验证再加入选项。macOS x86_64 使用官方 macos-26-intel runner，arm64 使用 macos-latest。

## 发布到 Releases

例：发布一个 `0.3.1-rc.1` 预发布版，选择版本号 `0.3.1-rc.1`、对应架构，勾选 publish，release_type 选 prerelease。发布后标签为 `v0.3.1-rc.1`。

正式发布时使用不含预发布后缀的版本，例如 `0.3.1`，release_type 选 stable。正式 Release 才能供在线安装器的 `releases/latest` 使用；草稿或预发布不会开启该入口。

各平台可以分别运行并加入同一个版本：

- 使用相同版本号、源码提交和 release_type。
- 同版本已有标签指向其他提交时拒绝发布，防止混入不同源码的程序。
- 同名文件摘要相同则复用；不同则保留已发布文件并报错，应使用新版本号。
- 不同平台使用各自的文件名和 `.sha256` 校验文件，独立发布不会相互覆盖公共校验清单。
- 已有 Release 的类型不会被另一个平台的默认选项改写。如需将草稿/预发布改为正式，可在 Releases 页面明确修改状态。
- 草稿也可由各平台分别追加产物；发布器通过有权限的 Releases 列表查找草稿，不会因草稿尚未公开而重复创建。

发布任务只上传该平台的运行包、必要的独立安装器、BUILDINFO/SBOM 和逐文件摘要。原始 App 目录、构建日志、开发报告及发布暂存清单留在 Actions，不上传 Releases。

LAN/VPS 在线安装分别需要 `netgo-server-installer-linux-<arch>` / `netgo-vps-installer-linux-<arch>`（`<arch>` 为 amd64 或 arm64） 及其 `.sha256`，以及对应运行 ZIP 和 ZIP 的 `.sha256`。若希望两类节点都在线安装，应将两个独立工作流发布到同一正式版本。

## 本地构建和计划

版本与架构也可从脚本参数设置。以下计划命令只展示参数，不安装工具或编译：

```powershell
./scripts/build-windows-client.ps1 -Version 0.3.1-dev -Arch amd64 -Plan
```

```sh
bash scripts/build-linux-client.sh --version 0.3.1-dev --arch amd64 --plan
bash scripts/build-linux-server.sh --version 0.3.1-dev --arch amd64 --plan
bash scripts/build-vps.sh --version 0.3.1-dev --arch amd64 --plan
python3 scripts/build-android-client.py --version 0.3.1-dev --arch arm64 --version-code 2 --plan
python3 scripts/build-macos-client.py --version 0.3.1-dev --arch x86_64 --build-number 2 --plan
python3 scripts/build-ios-client.py --version 0.3.1-dev --arch arm64 --sdk iphoneos --build-number 2 --plan
```

去掉 Plan/--plan 即执行构建。环境变量 NETGO_VERSION、NETGO_ARCH 可传入公共构建设置，脚本参数优先；具体架构仍以支持表为准。

Windows 站点版输出 Setup 和绿色版（入口 NetGo.exe），另有独立直连 ZIP（入口 NetGoRemote.exe）。Linux 桌面包保留 3 个程序、desktop 入口、摘要和许可证。LAN/VPS 运行维护使用 Go，最终用户不需要 Python。iOS 输出模拟器 ZIP 和未签名设备 IPA，macOS 输出 App ZIP。

### Android 双版本构建

需要 JDK 17、Android SDK 37.2、NDK 30.0.16248370 和 CMake 3.31.6。仅支持 Android 12 及以上 ARM64。Windows 从项目根目录先执行 `. .\scripts\project-environment.ps1`。使用 `python -B scripts/build-android-client.py --edition remote` 可单独构建远控版。追加 `--plan` 只检查参数和构建计划。

| `--edition` | 产物目录 | 应用 |
| --- | --- | --- |
| `both`（默认和 CI） | `dist/android-client` | 两个版本，发布流程收齐四个 APK 和 BUILDINFO 才打包 |
| `remote` | `dist/android-remote` | NetGoRemote，应用 ID 为 `org.netgo.remote`，无 VPN 服务，跳过 gomobile 绑定 |
| `full` | `dist/android-full` | NetGo，应用 ID 为 `org.netgo.client`，包含站点与独立直连 |

每个版本都有 `debug` 调试包和 `unsigned` 未签名包。正式安装前需对未签名包签名。构建脚本按版本检查清单、VPN 服务、Go 动态库、原生查看器和 ZIP 校验值。两个应用使用各自的 Android 沙箱。

## 工具链和验证范围

Actions 固定官方稳定版提交 SHA。当前锁定 Go 1.27.5、Node 26.15.1 LTS、OpenSSL 4.1.1、AGP 9.5.3、Gradle 9.9.4、Kotlin 2.5.0、Compose BOM 2026.12.00、SDK 37.2、NDK 30.0.16248370；Apple 使用稳定 Xcode。锁定输入见 upstream/versions.lock.json 及 apps/android/gradle/。

Windows 构建需要 UCRT64 GCC/CMake/Ninja 和 Python cryptography；Linux桌面需要 GTK4/OpenSSL/FFmpeg/libcurl、GStreamer core/base、gio-unix、X11/XTest 开发包，运行依赖与硬件插件见 [Linux 说明](../apps/linux/README.md)。Python用于开发侧构建、打包和发布，不是最终用户安装维护的依赖。

构建和发布成功不代表完整设备验收。未签名 APK/IPA 仍需签名；Apple 真机、跨设备远控、UAC/锁屏/多屏和长期运行状态见 [进度](PROGRESS.zh-CN.md)。安装使用说明见 [INSTALLERS](INSTALLERS.zh-CN.md)。

历史参数、产物及发布控制验证见 [工作流验证记录](https://github.com/sck03/NetGo/blob/cc36472058c310b7812089df60abdcc5d513e625/docs/evidence/2026-11-24-workflows/REPORT.zh-CN.md)。

2026-11-25 补记：Android 构建要求本机已安装 JDK 17（设置 JAVA_HOME），CI 通过 setup-java 明确提供。已移除多余的 Foojay 自动下载工具链插件，避免插件仓库解析失败阻断已有 JDK 的构建。其他锁定工具链不变。

源码验证 `verify-scripts.ps1` 可在没有 dist 安装包的工作区运行；正式安装包的二进制摘要、Wintun 签名与维护文件校验仍由包验证/安装器负责。全量测试应按主机容量限制编译并行度；上一阶段（`4b5d82f`）Go race 使用 `-p 1`，避免构建负载干扰短时序网络测试。本轮部署重构仅做定向验证。

存在共享依赖目录联接时，可加 `-SkipLinked` 保留这些目标并清理其他允许项；不传该参数仍拒绝联接。该参数不授权删除联接目标，也不放宽对子目录联接、源码与运行进程的保护。

## 容器发布

`build-container.yml` 手动选择 `amd64`、`arm64` 或 `both`，默认只构建验证。勾选 `publish` 后发布 GHCR；选择新版本号，已有版本标签不会覆盖。`latest` 仅接受稳定版本且同时构建两种架构。构建使用仓库锁定的 Go/Node 归档校验和，以及已应用 NetBird/Dex 补丁的源码；最终镜像不携带 Go、Node、源码缓存和测试工具链。两个架构均成功后才合成多架构版本标签。推送包含 BuildKit SBOM 和 provenance。

原有七个平台 Release 发布任务显式授予 `actions: read` 与 `contents: write`，容器发布授予 `packages: write`。每种架构的镜像构建都执行 `npm test`、前端生产构建和 Go 包测试，覆盖模型、存储、账号和 API。随后运行 [启动和重启测试](CONTAINERS.zh-CN.md#隔离容器验证)，通过后才进入可选发布步骤。平台构建和手动容器发布相互独立，各次构建对应的源码与运行记录见 [验证表](REFACTOR_CURRENT.zh-CN.md#github-actions-构建)。
