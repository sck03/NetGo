# 构建

Rust 1.101.0，Node 26.15.1，Python 3.11 以上。Rust 直接依赖固定为核对过的稳定版，Cargo.lock 固定完整解析。TypeScript 保持 6.0.3：7.1.2 的原生编译器不提供 vue-tsc 需要的 `typescript/lib/tsc`，也不符合项目零 Go 构建要求。GPUI 的预发布传递依赖随其稳定发行版锁定，不自行替换。

Windows 先将 GCC、CMake、Ninja 加入当前进程 PATH，通过以下入口运行：

```powershell
.\scripts\run-local.ps1 python -B scripts/prepare-rust.py --native
.\scripts\run-local.ps1 python -B scripts/build-rust.py --target windows
```

使用 GNU Rust 宿主工具链和 target、官方 Wintun 0.14.1 签名 DLL、Microsoft SDK FXC。仅向 MSVC 宿主安装 GNU target 会导致 GPUI 的资源编译格式不匹配；使用 `1.101.0-x86_64-pc-windows-gnu` 工具链。FXC 可通过 `GPUI_FXC_PATH` 指向项目内 `.tools/windows-sdk/fxc.exe`；其 DLL 从 SDK 同一 bin 目录提取。准备脚本验证原生 JSON 与 Wintun 归档校验和。外部下载 TLS 验证失败时保留错误，使用已经校验的项目内官方归档，不关闭 TLS 验证。

Linux 服务端和 VPS 构建需要 musl-tools、C/C++ 编译器、CMake、Ninja、Python、Node 和对应 Rust musl target。Linux GPUI 客户端依赖 GTK4、GStreamer、FFmpeg、X11、XTest、XRandR（Ubuntu 的 `libxrandr-dev`）、fontconfig、Wayland、Vulkan 和 xkbcommon 开发包。首次构建 Linux 或 macOS 桌面端时运行一次 `python3 -B scripts/prepare-rust.py --native` 准备媒体库所需的 JSON 头文件。

```sh
python3 -B scripts/build-rust.py --target linux-server --arch amd64
python3 -B scripts/build-rust.py --target vps --arch arm64
python3 -B scripts/build-rust.py --target linux-client
```

macOS 在 macOS 14 以上的 Xcode 环境编译，支持 arm64 和 x86_64。Android 使用 NDK 30、SDK 37.2、Java 17 和 arm64 Rust SDK，Gradle 版本由仓库固定。

iOS 最低部署版本为 17。构建脚本分别生成 iphoneos 与 iphonesimulator 工程，把 ARCHS 固定为对应的 Rust 架构。主应用和 PacketTunnel 扩展都使用静态归档的完整路径链接原生桥和 Rust SDK，避免 Xcode 在 Cargo 输出目录选中同名动态库。打包前对两个可执行文件分别执行 `xcrun otool -L`，发现系统库和 Swift 运行库以外的动态依赖即停止打包。

CI 使用 Intel macOS 交叉编译 arm64 iOS 目标。Apple ZIP 保留完整的 .app 根目录。CI 关闭签名，未启动 arm64 模拟器。真机运行还需签名、配置 NetworkExtension 权限并验证系统授权流程。

```sh
python3 -B scripts/build-rust.py --target macos --arch arm64
python3 -B scripts/build-rust.py --target android --arch arm64
python3 -B scripts/build-rust.py --target ios --arch arm64
```

## 客户端产物

所有缓存、临时文件和下载工具放在 `.cache/toolchain`、`.cache/tests` 和 `.tools`。构建输出在 `dist`。使用 `--plan` 查看目标配置。Windows、Linux 客户端、macOS 可用 `--remote-only` 只打包独立版。桌面两版共用二进制实现，按发行文件名选择功能和数据目录，请保留原文件名及同目录媒体库。

| 平台 | 完整版和独立版 | 资源及注意事项 |
| --- | --- | --- |
| Windows | `windows-client/NetGo.exe`、`remote-windows-amd64/NetGoRemote.exe` | 桌面入口嵌入 ICO，两个入口和后台程序使用 GUI 子系统。独立版只随附媒体 DLL 和说明、校验文件 |
| Linux | `netgo-desktop`、`netgo-remote` | 分发 `libnetgo_media.so`、桌面启动文件和 SVG。安装菜单时把 `share` 内容放入对应 XDG 数据目录，确保入口命令在 PATH |
| macOS | `NetGo.app`、`NetGoRemote.app` | ZIP 保留 .app 根目录，Info.plist 引用 Resources/NetGo.icns |
| Android | full、remote 两种 Release APK | 使用自适应图标和单色图层。仓库构建未配置发行签名，安装前须使用自己的签名 |
| iOS | iphoneos、iphonesimulator 各一个 NetGo.app | 单一应用内提供直连与站点，含 AppIcon 资源目录和 NetGoTunnel 扩展。真机安装需签名与授权 |
| Web | `apps/ui/dist` | Vite 生产输出，站点导航与浏览器图标使用 NetGo 标识 |

Linux 桌面预编译包基于 Ubuntu 24.04。媒体库动态链接 `libavcodec.so.60`、`libavutil.so.58`、`libswscale.so.7`，还需要 GTK4、GStreamer、X11、XTest 和 XRandR。桌面程序需要 XCB 和 xkbcommon。其他发行版若提供不同的 FFmpeg 主版本，建议在目标环境重新编译媒体库。Android 两种 APK 均包含 arm64 JNI 和对应的 C++ 运行库。

`BUILDINFO.json` 记录 Git 提交、目标、版本、架构和后端。`protocol`、`schema`、`remote_wire_version` 由 [build_config.py](../scripts/build_config.py) 读取 [Rust 版本常量](../crates/domain/src/lib.rs)。打包需要可解析的 Git HEAD。`SHA256SUMS` 覆盖同目录发布内容。两者位于桌面压缩包内，移动版与 APK 或应用压缩包同级。Android 仅收集 full 和 remote 各一个 release APK。构建任务的产物可在 [GitHub Actions](https://github.com/sck03/NetGo/actions/workflows/rust.yml) 里按提交下载。

## 更新跨端契约

修改 Rust 公共模型、权限常量、连接样本或共享文案后运行 `python -B scripts/generate-contracts.py`，提交一并生成的 `packages/ui/models.generated.ts`、Android 的 `RemoteMessages.kt` 和 Apple 的 `ClientContract.swift`。仅管理台使用的组合视图保留在 `packages/ui/admin-views.ts`。新增结构体或字段类型时先扩展生成器的选取范围与类型映射。CI 使用 `--check` 校验生成物，不会代为更新文件。

## 定向验证与清理

GitHub Actions 先用 GCC 和 G++ 独立编译各个公开的 C11 和 C++20 头文件，并检查 SDK 导出名称与管理台路由。随后检查格式、核心库、生成契约和构建资源，运行 Web 测试和生产构建。Android 执行 `:app:test`，覆盖 JNI 签名和主机清单，检查完整版主机契约的 JUnit 报告。iOS 任务使用 Swift 编译并运行主机清单、连接状态、隧道生命周期和下载任务测试。

macOS 的 arm64 和 x86_64 两个任务均使用 Intel 构建机，Cargo 并行度限制为 2。Rust 与 CMake 分别指定目标架构。打包前通过 `xcrun lipo -verify_arch` 验证桌面主程序、媒体库和完整版的后台程序。手动构建可通过 `macos_arch` 选择单一架构。

本地 Windows 可按变更范围选择命令。在同一个 PowerShell 进程加载项目环境。服务端会嵌入管理台静态资源，清理工作区后先生成 `apps/ui/dist`。

```powershell
. ./scripts/project-environment.ps1
npm.cmd ci --ignore-scripts
npm.cmd run build
npm.cmd test
cargo fmt --all --check
cargo check --workspace --locked --all-targets
cargo test --locked -p netgo-domain -p netgo-store -p netgo-network -p netgo-core -p netgo-service --lib
python -B scripts/check-rust.py --native-headers
python -B scripts/generate-contracts.py --check
python -B -m unittest discover -s tests/build
```

停止客户端和构建任务后，先运行 `./scripts/clean-workspace.ps1 -AuditName local-build -IncludeTestData -IncludeToolchains` 查看范围。核对 `.cache/cleanup/local-build/cleanup-plan.json`，确认目录内仅有可重建文件，使用相同参数加 `-Apply` 执行。`-ReviewedPaths` 可显式选择已核对的生成目录或安装包，包含 `dist/windows-client`、`dist/remote-windows-amd64` 和对应的版本化 ZIP。只有确认不再使用时才选择这些路径。删除依赖缓存后首次构建需要重新下载并编译。
