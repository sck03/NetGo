# 执行方案与源码追踪

2026-12-23 更新。当前 API v2 / schema 10。独立模式、站点修复、历次回归和各平台构建结果见[当前重构记录](REFACTOR_CURRENT.zh-CN.md)。下表包含历史证据，平台结果以各自提交为准。

| 需求 | 实现入口 | 已有验证证据（对应各自提交） | 仍须验收 |
| --- | --- | --- | --- |
| 无站点直连 | [C 接口](../packages/remote-client/include/netgo_remote_direct.h)、remote-transport、各原生客户端 | Windows 独立和完整目标、TLS 回环、权限协商、拒绝与停止 | 桌面双机、移动端到桌面、IPv6、换网与系统权限 |
| 独立无人值守 | [公共身份与授权](../packages/remote-client/include/netgo_remote_device.h)、Windows/Linux/Apple 存储适配、Android Keystore、登录项和确认弹窗 | Windows 公共与平台授权回归，Linux 私有文件与持久身份回归，限时与权限子集、撤销和恢复；Android JNI 及 C11 编译 | 平台完整构建另列；用户切换、系统存储、Keystore/TCC/门户、真实登录恢复和跨设备实测仍待验收 |
| 桌面发布验收 | [矩阵](../tests/network/desktop_cases.py)、[证据审阅](../tests/network/evidence.py) | 模式、平台、版本一致性及最短时长检查；自动化不能标为实测 | D01–D15 各两种模式、I01–I10、U01–U06、S01–S03 |
| 站点和 Web 一致性 | internal/client、remote、store、site、packages/ui、apps/ui | 路由选择、站点恢复、授权生效时长、虚拟网段和授权草稿回归 | 真实站点续租、断线恢复与跨设备撤权 |
| 身份、设备签名和新数据库 | identity、model、store、api；Dex/NetBird补丁 | Go回归、Debian13新站点与28项真实TLS/IdP/API | 全设备登录、禁用、恢复矩阵 |
| 时钟偏差与会话期限 | controlpath、protocol、client；Windows transport；ui/auth.ts | Go ±24小时、Windows/前端 ±1小时及修改本机日期回归 | 设备休眠、长时间断网与服务端校时 |
| 账号身份隔离 | site/account.go、client、vault；Windows controller/remote | 独立设备种子/WireGuard profile、真实VPS客户端跨账号连接 | 多系统用户与设备迁移 |
| 控制候选和VPN路由保护 | controlpath/dial_*、上游保护socket、Windows物理接口绑定、macOS网络脚本 | TLS候选/回退、互联网模式下公网控制与中继 | 多WAN、IPv6、TCP-only/NAT完整场景 |
| 旁路由与内核撤权 | session、gateway、privileged、engine/netbird | 192.168.19.254 DNS/Fake-IP HTTPS、显式LAN HTTPS、未授权拒绝和撤权断流 | 完整TCP/UDP、IPv6及非合作客户端矩阵 |
| 服务器本机LAN服务权限 | gateway input、reconcile、server unit | 精确服务器IP资源生成主机策略；AF_NETLINK修复与真实HTTPS | 更多服务/端口和IPv6 |
| LAN/VPS一键维护 | internal/node、netgoctl、netgo-vpsctl；独立安装脚本 | Go菜单、证书/端口/VPS导入、失败恢复回归和实机生命周期 | 新系统/发行包下载和完整故障演练 |
| Windows | apps/windows、系统网络准备器 | NetGo.exe编译、10个定向CTest目标；管道取消、Agent恢复、站点引导、异步文件和编解码 | Win10/11实机崩溃/休眠/显示切换、跨设备音视频；UAC/多屏功能仍待实现 |
| Linux图形客户端 | apps/linux、desktopinstall | GTK/FFmpeg、6 CTest、Xvfb；普通用户IPC、更新失败恢复、卸载/重装 | 物理桌面、Linux主机/X11/Wayland和音频 |
| Android | apps/android、mobile/android.go、共享C ABI | VPN AAR/JNI/Kotlin/APK/lint及独立工作流 | Android实机VPN/远控/IME/恢复 |
| macOS/iOS | apps/apple、mobile/ios.go、vault/darwin.go | SwiftUI/ObjC++/Packet Tunnel；独立App/模拟器/未签名设备构建 | 签名、权限、macOS/iPhone/iPad实机 |
| 管理端接口 | [请求](../packages/ui/admin-api.ts)、[服务端注册](../internal/api/server.go)、[共享路由样例](../tests/contracts/admin-routes.json) 和生成类型 | 24 个方法对应 22 条管理路由和 2 条共享路由。Go 检查注册表，Node 检查请求方法、路径和查询编码，生成类型与 Go DTO 一致 | 跨设备状态与流量计数 |
| 管理端交互 | [轮询](../packages/ui/poll.ts)、[搜索分页](../apps/ui/src/useChoicePage.ts)、[浏览器回归](../tests/browser/admin.py)及[独立工作流](../.github/workflows/test-admin-console.yml) | 设备与会话独立分页、搜索与刷新竞态、隐藏恢复、审计重置、权限保留。生产页面在 10 个视口通过 HTTPS 回归，检查页面异常、请求失败和响应状态 | 部署环境的 Dex 登录和移动端交互 |
| 账号创建补偿 | [补偿测试](../internal/accounts/cleanup_cancel_test.go)、accounts/cleanup_admin、store/account_cleanup_admin | 查询和删除超时后重开文件库，验证持久化退避、到期重试和已解析 ID 复用 | 真实身份提供方中断与恢复 |
| 短写与身份读取 | internal/store 下的 group_write、write_batch、user_metadata 和 queries | 定向改名、审计失败回滚、同名无写入、批内撤权、外层事务复用写锁。机械盘每次分配字节减少约 10.7%，[P95 中位数为 250.90 ms](PERFORMANCE_BASELINE.zh-CN.md#2026-12-14-sqlite-混合负载复测) | 机械盘 50 并发 P95 稳定低于 150 ms |
| 容器服务 | deploy/container、tests/container、build-container.yml | amd64 和 arm64 正式镜像构建，隔离验证网页、CLI、模拟断连恢复、重启后管理员和签名种子状态 | 真实管理服务与网关、宿主网络、升级回滚 |
| 远控会话与媒体 | internal/remote、packages/remote-*、平台适配 | 主机/授权/持钥证明/一次消费/撤权/票据/C ABI/TLS回归；采集和媒体接入 | 完整overlay音视频、输入、多屏、硬件负载、剪贴板/文件实机及RD-A01–A14 |
| 交付、许可和仓库 | 七个平台工作流、容器自动验证与手动发布、package-*、THIRD_PARTY_NOTICES | 运行文件白名单、Go维护、秘密/缓存忽略和稳定工具链锁定 | 发行签名、72小时和完整设备证据 |

局部VPN、API和生命周期成功不代表所有远控、设备或A01–A33完成。最新事实见 [进度](PROGRESS.zh-CN.md) 与 [当前重构记录](REFACTOR_CURRENT.zh-CN.md)，历史索引保留原提交的验证结果。

| 本轮新增维护边界 | 源码入口 | 定向证据 |
| --- | --- | --- |
| 原生刷新恢复屏障 | client/control、windows/controller、remote-client/remote_control | 丢响应后立即恢复、持续失败屏障、撤权不重试、取消与共享错误分类 |
| 创建异常与管理契约 | accounts/cleanup_admin、store/account_cleanup_admin、api/admin_dto、ui/AccountCreations | 服务器等待边界、慢请求复用、翻页取消、错误恢复；生成类型与生产构建 |
| 有界查询与事务 | store/admin、remote_policy、remote_dependencies、model/network_policy | 查询取消、相关实体隔离、回滚/撤权与历史保留、展示编辑不触发策略重算 |
| 远控调度与视频 | [采集节奏](../packages/remote-client/include/remote_capture_pacing.hpp)、[视频接收](../packages/remote-client/include/remote_video_flow.hpp)、Windows GPU 编码器 | 关键帧恢复、输入样本预留、异步文件往返和取消、行距和颜色边界。Windows 30 帧合成序列在 Debian 从头解码 30 帧、中途解码 15 帧。最终显示帧率待双机验证 |

2026-11-29 增量：部署渲染统一到 Go；原生安装与版本链接对齐；Compose 复用节点初始化、配置和密码维护；管理凭据自动轮换与永久清理失败状态已接入；撤销结果立即更新前端；Linux helper 使用显式组共享 IPC。容器完整部署和 Linux 新增运行测试待原生环境执行，本轮本机只做定向检查，不能套用上一轮全平台结果。
