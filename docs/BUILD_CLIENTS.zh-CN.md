# 构建

使用 Rust 1.101.0、Node 26.15.1 和 Python 3.11 以上。直接依赖按各自的稳定发行版选取，Cargo.lock 与 package-lock.json 固定解析结果。本轮已核对官方 npm latest，Vue 3.5.48、Vite 8.4.6、plugin-vue 6.1.2 与 vue-tsc 3.4.5 已是对应的最新稳定版。Vue 类型检查保留当前兼容的 TypeScript 6.0.3。实装 TypeScript 7.1.2 后，vue-tsc 因加载不再导出的 `typescript/lib/tsc` 而失败，已恢复兼容版本并验证生产构建。GPUI 上游选择的传递依赖随稳定版锁定。

2026-12-31 核对 crates.io 后，将 serde_json、thiserror、reqwest、hyper-util、yuv 和 zbus 分别升级至 1.0.158、2.0.28、0.13.6、0.1.23、0.8.24 和 6.11.1。`route_manager` 保留 0.2.18，0.2.19 会引入 `netlink-packet-route 1.0.0-rc3`，本轮升级未新增预发布依赖。libaom-sys 0.18.1 及其 libaom 3.15.3 已是本轮核验的最新稳定版。

Windows 先将 MSYS2 UCRT64 的 GCC、CMake 和 Ninja 加入当前进程 PATH，准备 Git for Windows 的 Perl。通过仓库脚本执行以下命令。

```powershell
.\scripts\run-local.ps1 python -B scripts/prepare-rust.py --native
.\scripts\run-local.ps1 python -B scripts/build-rust.py --target windows
```

使用 GNU Rust 宿主工具链和 target、官方 Wintun 0.14.1 签名 DLL、Microsoft SDK FXC。仅向 MSVC 宿主安装 GNU target 会导致 GPUI 的资源编译格式不匹配，使用 `1.101.0-x86_64-pc-windows-gnu` 工具链。FXC 可通过 `GPUI_FXC_PATH` 指向项目内 `.tools/windows-sdk/fxc.exe`，其 DLL 从 SDK 同一 bin 目录提取。准备脚本下载 NASM 3.02、Wintun 与 Microsoft.Windows.SDK.CPP 10.0.28000.3231，流式核验归档校验和，SDK 使用官方 NuGet SHA512。SDK 缓存归档包含版本号，仅在安装的 `version.txt`、FXC 和所需 DLL 均匹配时复用，避免升级后继续使用旧缓存。下载证书验证失败时保留实际错误，使用已经校验的项目内官方归档，不关闭 TLS 验证。

Linux 站点和 VPS 在对应架构的主机上构建，需要 musl-tools、C/C++ 编译器、CMake、Ninja、Python 和对应 Rust musl target。仅站点构建需要 Node 来打包 Web。Linux 桌面使用 glibc、XCB、xkbcommon、Wayland、Vulkan、fontconfig 与 GStreamer 1.24 以上的开发包。Ubuntu 24.04 的软件包清单见 [CI](../.github/workflows/rust.yml)。

```sh
python3 -B scripts/build-rust.py --target linux-server --arch amd64
python3 -B scripts/build-rust.py --target vps --arch arm64
python3 -B scripts/build-rust.py --target linux-client
```

macOS 桌面仅支持 Apple Silicon（arm64），最低系统版本为 macOS 14；在 Xcode 环境编译，另需 CMake。Rust 目标固定为 `aarch64-apple-darwin`，不再提供 Intel 或 Universal 构建。共享构建配置拒绝其他 macOS 架构，包括通过 `NETGO_ARCH` 传入的值；桌面应用和网络代理入口也在直接 Cargo 构建时拒绝 Intel macOS。Android 使用 NDK 30、SDK 37.2、Java 17 和 arm64 Rust SDK，Gradle 版本由仓库固定。

Android target 37 的本地网络运行时授权与 VPN 授权独立处理。full 站点连接先申请本地网络访问，再申请系统 VPN，服务启动时复查；直连按目标地址与实际路由判断是否需要本地网络授权。拒绝后展示恢复说明及系统设置入口。参见 [Android 本地网络权限](https://developer.android.com/privacy-and-security/local-network-permission)，权限声明和编译成功不能替代真机授权验证。

iOS 最低部署版本为 17。构建脚本分别生成 iphoneos 与 iphonesimulator 工程，把 ARCHS 固定为对应的 Rust 架构。主应用和 PacketTunnel 扩展都使用静态归档的完整路径链接 Rust SDK，避免 Xcode 在 Cargo 输出目录选中同名动态库。打包前对两个可执行文件分别执行 `xcrun otool -L`，发现系统库和 Swift 运行库以外的动态依赖即停止打包。

iOS 的独立 CI 任务仍使用 Intel macOS 宿主交叉编译 arm64 iOS 目标，与 macOS 桌面支持的处理器范围分开。Apple ZIP 保留完整的 .app 根目录。iOS CI 关闭签名，未启动 arm64 模拟器。真机运行还需签名、配置 NetworkExtension 权限并验证系统授权流程。

```sh
python3 -B scripts/build-rust.py --target macos --arch arm64
python3 -B scripts/build-rust.py --target android --arch arm64
python3 -B scripts/build-rust.py --target ios --arch arm64
```

站点与 VPS 的服务端二进制使用 `--profile server`，继承 release 的优化并保留 panic 栈展开。客户端保持 release 构建。站点保留默认 `site` feature。VPS 使用 `--no-default-features --bin netgoctl --bin netgo-relay`，跳过前端构建和站点可执行文件。容器仅构建部署描述中使用的站点进程。

## 客户端产物

所有缓存、临时文件和下载工具放在 `.cache/toolchain`、`.cache/tests` 和 `.tools`。构建输出在 `dist`。使用 `--plan` 查看目标配置。Windows、Linux 客户端、macOS 可用 `--remote-only` 只打包独立版。桌面两版共用二进制实现，由发行文件名或显式 `--remote-only` 统一选择功能、登录启动和数据目录，请保留原文件名。媒体模块编入桌面程序。站点、VPS 和桌面包在独立临时目录内生成清单，压缩成功后才替换对应 ZIP。

构建差异不得被语言统一或界面复用抹平。主控、被控与网络角色分别见[能力矩阵](ARCHITECTURE.zh-CN.md)：移动端当前只提供主控与文件交换，Web 仅管理；Android remote 不打包系统 VPN，站点 helper 与 VPS relay 分别发布。运行时仍要核对授权与实际能力，编译通过不表示录屏、输入、硬解或系统 VPN 已获系统许可。

| 平台 | 完整版和独立版 | 资源及注意事项 |
| --- | --- | --- |
| Windows | `NetGo.exe`、`NetGoRemote.exe` | 完整版包含 netgo-agent 、Wintun 和系统服务安装模块，两版均包含每用户安装/卸载脚本及 libaom 许可与专利条款 |
| Linux | `netgo-desktop`、`netgo-remote` | 分发桌面启动文件和 SVG。安装菜单时把 `share` 内容放入对应 XDG 数据目录，确保入口命令在 PATH |
| macOS arm64 | `NetGo.app`、`NetGoRemote.app` | ZIP 名称包含 `macos-arm64`，保留 .app 根目录，Info.plist 引用 Resources/NetGo.icns |
| Android | full、remote 两种 Release APK | 使用自适应图标和单色图层。仓库构建未配置发行签名，安装前须使用自己的签名 |
| iOS | iphoneos、iphonesimulator 各一个 NetGo.app | 单一应用内提供直连与站点，含 AppIcon 资源目录和 NetGoTunnel 扩展。真机安装需签名与授权 |
| Web | `apps/ui/dist` | Vite 生产输出，站点导航与浏览器图标使用 NetGo 标识 |

Windows 解压包可以直接运行，也可以在包目录执行 `./install-client.ps1`，安装到当前用户的 `%LOCALAPPDATA%/NetGo` 或 `NetGoRemote` 并创建开始菜单快捷方式。可用 `-Destination` 指定安装目录、`-NoShortcuts` 跳过快捷方式。更新前先从托盘退出程序并停止网络服务，再运行新包脚本。安装脚本不自动开启共享或登录启动；在客户端设置中按需启用。运行安装目录中的 `./uninstall-client.ps1` 只移除安装清单内的程序和对应入口，保留用户数据目录、配置、身份、可信设备和交换文件。

### 可选的 Windows 系统网络服务

仅完整版提供 `network-service.ps1`。需要在系统启动时先准备站点网络代理时，请以拟使用该客户端的管理员账号打开 64 位 PowerShell，在可信完整发行包目录运行下列命令。

```powershell
./install-client.ps1 -NetworkService
Get-Service NetGoNetwork
```

该选项拒绝 `-RemoteOnly` 和自定义 `-Destination`。应用固定安装到 `%ProgramFiles%\NetGo`，目标目录须由安装脚本新建。网络进程以 LocalSystem 身份独立运行，只提供本站点网络所需的本机 IPC。安装账号对程序和控制令牌只有读执行权，管理员和 SYSTEM 管理受保护的 `%ProgramData%\NetGoNetwork\State`。桌面共享、录屏和输入继续在登录用户进程中完成。请重新导入站点资料，按需记住登录。不会导入每用户代理的登录凭据。

升级或移除前，先退出托盘程序。由原安装账号在管理员 PowerShell 运行 `& "$env:ProgramFiles\NetGo\uninstall-client.ps1"`。脚本核对安装目录、账号和服务命令行，停止并注销对应服务，保留网络状态和用户资料。升级时再从新包执行安装。独立远控版无需该步骤。

Android 两种变体分别从 `.cache/toolchain/android-jni/{full,remote}/arm64-v8a` 取库。full 启用 `android-vpn`，remote 使用 `--no-default-features`。打包时检查 APK 内实际 ABI、原生库与 JNI 导出，防止混用。Android 构建不导出桌面 C 接口。

## 媒体依赖

| 平台 | 采集与播放 |
| --- | --- |
| Windows | Windows Graphics Capture、D3D11、Media Foundation、WASAPI 和 libaom。Windows N 系统需要可用的媒体功能 |
| macOS | ScreenCaptureKit、VideoToolbox、Core Media、AudioToolbox 和 libaom。按需授予屏幕录制与辅助功能权限 |
| Linux | X11 使用 ximagesrc 与 XTest。Wayland 使用桌面门户和 PipeWire。音频采集使用 PulseAudio 兼容的默认监听源 |
| Android | Rust JNI 和 MediaCodec，arm64 APK 只需要项目的 `libnetgo_sdk.so`。AV1 硬件探测覆盖 1080p60、1080p30、720p30，创建时复核实际尺寸和帧率。H.264 优先硬件，保留系统解码器回退 |
| iOS | SwiftUI 经 C ABI 与 Rust SDK 连接，AV1 仅在系统提供硬件解码时启用 |

Linux 预编译包基于 Ubuntu 24.04。安装发行版的 GStreamer base、good、bad、ugly 及 libav 插件组，按桌面环境补充 PipeWire、portal 后端和 PulseAudio 插件。用 `gst-inspect-1.0` 逐个核验。H.264 需要 h264parse、解码器和 vah264enc、nvh264enc、x264enc、openh264enc 之一。AV1 需要 av1parse，共享端尝试 vaav1enc、nvav1enc、av1enc，观看端需 dav1ddec、av1dec、avdec_av1、vaav1dec 或 nvav1dec。插件可用性及许可取决于发行版。Windows 与 macOS 的 AV1 通过 libaom-sys 构建，发布包从同一版本源码复制 LICENSE 和 PATENTS。

## 发布清单

`BUILDINFO.json` 记录 Git 提交、目标、版本、架构和后端。`protocol`、`schema`、`remote_wire_version` 由 [build_config.py](../scripts/build_config.py) 读取 [Rust 版本常量](../crates/domain/src/lib.rs)。打包需要可解析的 Git HEAD。`SHA256SUMS` 覆盖同目录发布内容。两者位于桌面和服务端压缩包内，macOS 位于应用的 Contents/Resources 目录，移动版与 APK 或应用压缩包同级。Android 仅收集 full 和 remote 各一个 release APK。构建任务的产物可在 [GitHub Actions](https://github.com/sck03/NetGo/actions/workflows/rust.yml) 里按提交下载。

Windows CI 在上传前运行 `python -B scripts/verify-windows-packages.py --version <版本> --commit <提交>`，核对两版 ZIP 的 CRC、文件清单、SHA256、版本与提交、AMD64 PE 格式及两版共用的桌面程序。独立版不得混入网络代理或 Wintun。校验失败会阻止上传，文件校验仍不能代替程序启动和系统权限测试。

`--version` 或 `NETGO_VERSION` 选择的完整 SemVer 通过进程内 `NETGO_BUILD_VERSION` 编入 Rust 应用，和发布清单、原生应用版本保持一致。直接使用 Cargo 时默认采用 workspace 版本。Apple 的 `CFBundleShortVersionString` 只写入三段数字，预发布及构建标识保存在 `NetGoBuildVersion` 中。Android 和 iOS 在独立暂存目录收集本次产物并生成清单，全部成功后替换对应发行目录；中途失败保留上一组有效产物。只构建一个 iOS SDK 时，清单不会包含上次构建的另一个 SDK 或旧版本。

原生依赖下载先写入项目内的临时目录，完整取得后才发布到缓存路径。网络中断不会留下被下次运行误认为完整归档的文件。下载仍执行系统 TLS 校验及已有归档校验和检查。

## 更新跨端契约

修改 Rust 公共模型、权限常量、默认连接权限 `DEFAULT_REMOTE_CAPS`、连接状态样本 `tests/contracts/connection.json`、共享文案或 `assets/i18n/remote-shortcuts.json` 后运行 `python -B scripts/generate-contracts.py`，提交一并生成的 `packages/ui/models.generated.ts`、桌面的 `ui/session/shortcuts.rs`、Android 的 `RemoteMessages.kt` 和 Apple 的 `ClientContract.swift`。管理台组合视图由 Rust service 生成模型。观看端 ABI 7 传入一次性密码指针和长度，无密码传 NULL 和 0。主机 ABI 8 的直连入口借用设备注册表。设备 ABI 2 提供信任编辑和固定密码设置。直连地址解析需要本机身份。新增结构体或字段类型时先扩展生成器的选取范围与类型映射。修改公开 C 头文件后另运行 `python -B scripts/native_contracts.py`，更新 SDK 内随 Rust 编译执行的函数签名、字段类型、大小、对齐与偏移断言，包含类型别名的断言由生成器维护。CI 检查生成物，不会代为更新文件。

## 定向验证与清理

GitHub Actions 先用 GCC 和 G++ 独立编译各个公开的 C11 和 C++20 头文件，检查 SDK 导出、ABI 断言生成物、JNI 参数和返回类型、伴生对象作用域及管理台路由。SDK 的实际 C ABI 签名与布局由 Rust 编译器检查；iOS 专属入口还需 iOS 目标编译。随后检查格式、核心库、生成契约和构建资源，运行 Web 测试和生产构建。Android 执行 full 与 remote 两个 flavor 的 Debug 单元测试，检查完整版主机契约的 JUnit 报告。iOS 任务使用 Swift 编译并运行主机清单、连接状态、隧道生命周期和下载任务测试。

[主机 C 调用测试](../tests/remote/host_lifecycle.c)链接实际的 Rust 动态库。它通过模拟控制回调取得本机地址，注册后在就绪回调中取消，确认回收时已注销，再销毁句柄。需要本机回环 TCP 29990 可用。该用例验证外部调用和生命周期，不调用操作系统采集或输入。共享检查任务会在 Linux 运行该用例。

Apple 下载存储的独立测试注入文件名校验接口，无需链接 SDK；正式应用由 `ClientModel` 注入 Rust ABI 校验器。文件名规则本身由 SDK 的 ABI 边界测试验证，core 仅测试安全的业务接口。Android 的纯逻辑滚轮测试包含小数余量、双轴隔离、非有限值和单次裁剪；Android / Swift 快捷键测试覆盖远端系统识别、组合键差异与反序释放。按改动范围选择定向测试即可，不要求每次重新构建全部发行包。

向 main 提交拉取请求时，除共享检查外，修改共享 Rust、构建脚本或对应客户端路径会触发受影响原生端验证：Windows / Linux / macOS 检查桌面目标，Android 检查 JNI SDK 并编译两个 flavor 的测试，Apple 编译单个 arm64 模拟器 Debug 应用和 PacketTunnel 扩展。后者不签名、不 archive、不打包两个 SDK，也不代表真机验证。推送 main 或手动触发时执行对应的原生产物构建。

macOS 桌面 CI 使用 `macos-26` 的原生 arm64 构建机，Cargo 并行度限制为 2。拉取请求检查与发行打包均固定为 arm64，不再保留架构矩阵或 `macos_arch` 手动选项。打包前通过 `xcrun lipo -verify_arch arm64` 验证桌面主程序和完整版的后台程序。

Linux 的光标测试会移动指针，只在独立 Xvfb 显示中运行。它验证 H.264 与 AV1 合成流、关键帧刷新和光标移动时背景保持稳定。

```sh
NETGO_TEST_XVFB=1 xvfb-run -a -s '-screen 0 1024x768x24' \
  cargo test --locked -p netgo-media --lib -- --ignored synthetic_stream_and_refresh xvfb_moving_cursor --test-threads=1
```

本地 Windows 可按变更范围选择命令。在同一个 PowerShell 进程加载项目环境。服务端会嵌入管理台静态资源，清理工作区后先生成 `apps/ui/dist`。

```powershell
. ./scripts/project-environment.ps1
npm.cmd ci --ignore-scripts
npm.cmd run build
npm.cmd test
cargo fmt --all --check
cargo check --locked -p netgo-desktop
cargo test --locked -p netgo-service --lib ddns::tests
cargo test --locked -p netgo-service --lib signed_
cargo test --locked -p netgo-store --lib
cargo test --locked -p netgo-core --lib remote::
cargo test --locked -p netgo-sdk --lib remote::
cargo test --locked -p netgo-media --lib
cargo test --locked -p netgo-desktop --bin netgo-desktop
python -B scripts/check-rust.py --native-headers
python -B scripts/generate-contracts.py --check
python -B -m unittest discover -s tests/build
```

桌面普通测试跳过标记为 ignored 的 GPUI 回环；涉及真实输入或采集的回归应在独立测试桌面运行。以上命令是可选的验证入口，本次实际执行范围与环境限制以[验证记录](RUST_REWRITE.zh-CN.md)为准。

停止客户端和构建任务后，先运行 `./scripts/clean-workspace.ps1 -AuditName local-build -IncludeTestData -IncludeToolchains` 查看范围。核对 `.cache/cleanup/local-build/cleanup-plan.json`，确认目录内仅有可重建文件，使用相同参数加 `-Apply` 执行。`-ReviewedPaths` 可显式选择已核对的生成目录或安装包，包含旧的解压目录、移动构建产物和版本化 ZIP。只有确认不再使用时才选择这些路径。删除依赖缓存后首次构建需要重新下载并编译。

清理按实际占用判断 Rust 构建进程。其他项目的编译输出只有在绝对路径及进程树均能明确排除本项目、路径无链接时才放行；本项目、归属不明、相对输出或路径别名仍阻止删除。Windows CI 运行 `test_windows_*.py`，覆盖安装、发布包和清理保护。本地可只运行 `python -B -m unittest discover -s tests/build -p test_windows_cleanup.py` 复验清理边界。

## 远程键鼠输入探针

[Windows 主机夹具](../tests/remote/input_probe_host.rs)和[无界面控制端](../tests/remote/input_probe_viewer.rs)通过真实直连链路测试定位、左右键、滚轮、F24、中文输入及 Shift 统一释放；控制端由 [core example](../crates/core/examples/remote-input-probe.rs) 启动，主机使用独立的 media 集成测试目标。请在专用、已解锁的 Windows 测试桌面运行，保持探针窗口可见；测试会移动指针并发送输入。每次使用新的项目内运行目录，避免读取旧邀请或旧结果。

在第一终端加载项目环境，生成控制端测试身份并启动主机。将地址占位符替换为控制端可达的宿主 IPv4；主机只接受这里生成的测试身份，默认等待 180 秒：

```powershell
. ./scripts/project-environment.ps1
$probeRoot = Join-Path $PWD ('.cache/tests/remote-input-probe/' + (Get-Date -Format 'yyyyMMdd-HHmmss'))
$viewerRoot = Join-Path $probeRoot 'controller'
$env:NETGO_INPUT_PROBE_ROOT = $probeRoot
$env:NETGO_INPUT_PROBE_PEER = (cargo run --quiet --locked -p netgo-core --example remote-input-probe -- identity $viewerRoot).Trim()
$env:NETGO_INPUT_PROBE_ADDRESS = '<控制端可达的宿主 IPv4>'
Write-Host "NETGO_INPUT_PROBE_ROOT=$probeRoot"
cargo test --locked -j 1 -p netgo-media --test remote-input-host remote_native_input_host -- --ignored --nocapture --test-threads=1
```

待第一终端显示 `probe ready` 后，在第二终端使用同一个运行目录启动控制端：

```powershell
. ./scripts/project-environment.ps1
$probeRoot = '<第一终端打印的 NETGO_INPUT_PROBE_ROOT>'
cargo run --locked -p netgo-core --example remote-input-probe -- run (Join-Path $probeRoot 'controller') (Join-Path $probeRoot 'host-ready.json')
```

两端都应成功。控制端 `controller/controller-result.json` 应含 30 条成功输入回执并收到视频，`native-result.json` 核对 7 个物理像素落点以及 Windows 实收的 12 类事件。`expected_pixels` 必须与 `actual_pixels` 完全一致。统一释放没有独立回执，窗口在确认 Shift 已松开之后才接受后续 F23。仅有授权或成功回执不足以判断系统已收到输入。

GPUI 观看窗口在独立 Windows 测试桌面另行验证。加载项目环境后运行 `cargo test --locked -j 1 -p netgo-desktop --bin netgo-desktop -- --ignored --exact ui::loopback::gpui_loopback --nocapture --test-threads=1`。夹具使用本机直连、独立测试身份和仅本次授权，确认首帧有效像素与持续取帧。通过真实窗口的 GPUI 事件分发，逐阶段核对黑边拒绝输入、缩放后坐标、点击、拖动与越界释放、双轴滚轮、A、Tab、Shift+Tab、Ctrl+C、焦点丢失与恢复、中文预编辑不外发、确认文字只发一次及陈旧输入法回调拒绝，并核对被控输入适配器事件顺序和回执。

需要向本地观看窗口提供鼠标和键盘事件时，在同一个独立桌面设置以下进程变量再运行测试。观看窗口就绪后的 12 秒内点击画面中心，按下并松开 A 和 Tab。测试仍由 GPUI 提交中文。

```powershell
. ./scripts/project-environment.ps1
$env:NETGO_TEST_NATIVE_INPUT = '1'
try {
    cargo test --locked -j 1 -p netgo-desktop --bin netgo-desktop -- --ignored --exact ui::loopback::gpui_loopback --nocapture --test-threads=1
} finally {
    Remove-Item Env:NETGO_TEST_NATIVE_INPUT -ErrorAction SilentlyContinue
}
```

两个 GPUI 模式的被控端均使用记录事件的输入适配器，避免同一桌面反复注入。因此它们验证本地观看窗口到被控适配器的链路，远端操作系统的实际注入需另外使用双机探针验证。覆盖范围与限制见[验证记录](RUST_REWRITE.zh-CN.md)。

发布版队列和像素缓冲基准使用 [tests/performance/run.ps1](../tests/performance/run.ps1)，默认保存三次测量、编译器与机器信息、源码和可执行文件哈希。它使用生产输入队列和桌面帧缓存，检查背压、移动合并和旧帧替换，记录操作延迟分位数、进程 CPU 与 RSS。测量范围及比较条件见[基准说明](../tests/performance/README.md)，队列耗时不能代替实际画面帧时间、端到端键鼠延迟或移动功耗。
