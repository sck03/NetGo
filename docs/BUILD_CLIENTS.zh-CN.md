# 构建

Rust 1.101.0，Node 26.15.1，Python 3.11 以上。Rust 直接依赖固定为核对过的稳定版，Cargo.lock 固定完整解析。TypeScript 保持 6.0.3：7.1.2 的原生编译器不提供 vue-tsc 需要的 `typescript/lib/tsc`，也不符合项目零 Go 构建要求。GPUI 的预发布传递依赖随其稳定发行版锁定，不自行替换。

Windows 先将 GCC、CMake、Ninja 加入当前进程 PATH，通过以下入口运行：

```powershell
.\scripts\run-local.ps1 python -B scripts/prepare-rust.py --native
.\scripts\run-local.ps1 python -B scripts/build-rust.py --target windows
```

使用 GNU Rust 宿主工具链和 target、官方 Wintun 0.14.1 签名 DLL、Microsoft SDK FXC。仅向 MSVC 宿主安装 GNU target 会导致 GPUI 的资源编译格式不匹配；使用 `1.101.0-x86_64-pc-windows-gnu` 工具链。FXC 可通过 `GPUI_FXC_PATH` 指向项目内 `.tools/windows-sdk/fxc.exe`；其 DLL 从 SDK 同一 bin 目录提取。准备脚本验证原生 JSON 与 Wintun 归档校验和。外部下载 TLS 验证失败时保留错误，使用已经校验的项目内官方归档，不关闭 TLS 验证。

Linux 服务端 / VPS：安装 musl-tools、C/C++ 编译器、CMake、Ninja、Python、Node；安装对应 Rust musl target。Linux GPUI 客户端需要 GTK4、GStreamer、FFmpeg、X11/XTest、fontconfig、Wayland、Vulkan 和 xkbcommon 开发包。

```sh
python3 -B scripts/build-rust.py --target linux-server --arch amd64
python3 -B scripts/build-rust.py --target vps --arch arm64
python3 -B scripts/build-rust.py --target linux-client
```

macOS 在 macOS 14 以上、Xcode 环境编译，支持 arm64 / x86_64。Android 使用 NDK 30、SDK 37.2、Java 17 和 arm64 Rust SDK，Gradle 版本由仓库固定。iOS 使用 Xcode、iOS 17 SDK 下限和 iphoneos / iphonesimulator Rust target；脚本生成 app 与 PacketTunnel 扩展工程，并将 Xcode ARCHS 固定为 Rust 静态库的架构。CI 使用 Intel macOS 编译 arm64 iOS 目标，避免 ARM runner 容量不足；只进行编译，不在 Intel 主机运行 arm64 模拟器。iOS 模拟器构建不替代真机签名、NetworkExtension 权限与系统弹窗验收。Apple ZIP 保留完整的 .app 根目录。

```sh
python3 -B scripts/build-rust.py --target macos --arch arm64
python3 -B scripts/build-rust.py --target android --arch arm64
python3 -B scripts/build-rust.py --target ios --arch arm64
```

所有缓存、临时文件和工具下载放在 `.cache/toolchain`、`.cache/tests` 和 `.tools`。发布输出在 dist，含 BUILDINFO.json 和 SHA256SUMS。重构删除了旧构建入口；统一入口的 `--plan` 可只显示目标配置。

GitHub Actions 的 Rust workflow 覆盖必要 Rust 检查和各平台构建。macOS 使用 ARM runner 编译两种架构，限制 Cargo 并行度；手动构建可通过 macos_arch 单独选择 arm64 / x86_64。不同平台的构建结果必须单独确认；Windows 本机通过不能标记其他平台已通过。
