# 原生远程桌面界面

2026-12-24 的界面重构覆盖 Windows、Linux、macOS、Android 和 iOS。2026-12-25 更新 Windows 独立直连、会话工具、画面刷新与全屏。完整版与独立桌面入口共用远控组件。

## 交互参考

参考 [RustDesk 的桌面主页](https://github.com/rustdesk/rustdesk/blob/024d2def16a17e120197edcfcf7d0a4df330b253/flutter/lib/desktop/pages/desktop_home_page.dart)和[远控页面](https://github.com/rustdesk/rustdesk/blob/024d2def16a17e120197edcfcf7d0a4df330b253/flutter/lib/desktop/pages/remote_page.dart)的设备入口、会话工具与画面层级，以及 [Remmina](https://gitlab.com/Remmina/Remmina) 的 GTK 原生客户端方向。仅借鉴交互组织，界面代码由 NetGo 实现；不引入这些项目的运行库、协议或服务。

Windows 独立直连参考 [RustDesk 的权限与确认设置](https://github.com/rustdesk/rustdesk/blob/8fb3cfc846f36ec0c4d9b42a0208fd3a007eb36c/flutter/lib/desktop/pages/desktop_setting_page.dart#L1238-L1482)及[远控和文件传输入口](https://github.com/rustdesk/rustdesk/blob/8fb3cfc846f36ec0c4d9b42a0208fd3a007eb36c/flutter/lib/common.dart#L2567-L2618)。控制端粘贴邀请后直接选“远程控制”或“仅观看”。被控端在来访确认或预授权时分别决定各项权限。NetGo 的文件菜单复用已认证的会话，上传和下载分别受限，无需重复建连或确认。

## 各平台布局

| 平台 | 连接与共享 | 远程会话 |
| --- | --- | --- |
| Windows | 独立直连页头显示 12 位短号并提供复制完整设备码的按钮。左侧分开连接、会话选项与本机共享。站点保留“本次权限” | 右侧显示画面、文件传输、全屏与断开。直连的键鼠开关、静音和剪贴板在会话选项中。支持 DPI 缩放与系统高对比度 |
| Linux | 可滚动侧栏组织站点、直连、共享和授权；长说明换行，设备授权操作纵向排列，使用 GTK 主题颜色 | 右侧画面与结束观看按钮；剪贴板和文件可展开；画面与输入继续共用原坐标映射 |
| macOS / iPad 宽窗口 | 900 点以上使用连接侧栏和会话区；窄窗口按卡片纵向滚动 | 键鼠、剪贴板、文件使用分组工具；下载存储继续独立于会话 |
| iPhone / iPad 窄窗口 | 未连接时展示连接卡片；活动会话优先展示 | 保留停止观看、文字、鼠标与文件操作；系统键盘和原生文件选择器沿用平台行为 |
| Android 手机 / 平板 | 未连接时显示直连、站点与下载卡片；连接后进入独立会话页面 | 840 dp 以上工具置于右侧，其余尺寸置于画面下方；分组工具可滚动，文字输入避让软键盘 |

移动端仍仅作为控制端。连接前默认仅观看，其他权限按次选择；会话中操作按钮继续检查实际授权。

## 结束观看与输入释放

- Android 通过独立状态区分连接中、已连接、已结束和异常结束。已连接时按实际权限启用操作。原生会话退出后移除画面和操作区，显示结束说明和“返回”。重建画面不会重启已结束的会话。已完成下载仍在下载卡片中。
- Windows 在暂停键鼠、切换全屏、失焦、取消操作和停止观看时释放本地鼠标捕获。最后一个按键松开或原生会话结束时，即使键鼠权限已经撤回，也要解除本地捕获。

## Windows 画面刷新与全屏

鼠标移动时，被控端会把光标位置变化合成到视频帧中。原来的窗口在每次收到新帧后，先把窗口底色、卡片和视频背景刷到画面上，最后才显示新帧。连续移动时，用户可能看到两帧之间露出的背景。

Windows 查看端现在复用解码完成的 BGRA 缓冲区。绘制背景时排除视频图像，保留上一帧，等新帧准备好再一次性绘入。仅视频区域更新时跳过侧栏和工具栏绘制。参考了 [FreeRDP 的 Windows 绘制流程](https://github.com/FreeRDP/FreeRDP/blob/8f9b706b36396b012128da5f82bdd4ef53b8a658/client/Windows/wf_event.c#L523-L541)和 [noVNC 的缓冲画面更新](https://github.com/novnc/noVNC/blob/20549ae8f89572fd1c5625a9bd8cb61beac3cfee/core/display.js#L251-L298)。

全屏沿用 [TigerVNC 按当前显示器选择全屏范围的做法](https://github.com/TigerVNC/tigervnc/blob/79a35c58fb0240c87ba7cca8815659526040cb9d/vncviewer/DesktopWindow.cxx#L1008-L1025)。按 F11 隐藏全部本地控件，画面按比例适配整个显示器。鼠标映射与画面使用同一矩形，黑边不接收点击。再次按 F11 或断开会话时恢复原窗口位置、大小和最大化状态。

同尺寸帧仅使图像矩形失效。首帧、分辨率变化、窗口缩放和断开时刷新完整显示区域，清除旧画面和黑边。已显示视频时，文件进度或状态文字变化单独更新，不重复缩放视频。

## 模块边界

- Windows `remote_window_ui` 负责布局、主题和绘制。`remote_session_menu` 生成菜单及文件名快照，`remote_window` 根据会话标识再次检查选择并提交命令。文件选择期间断开或重连不会将旧操作带入新会话。
- `remote_dialogs` 展示权限和期限，`remote_consent` 处理来访请求，`DirectDevice` 复用持久身份与授权存储。共享核心通过 `ng_direct_host_create_selective` 取得主机允许的权限子集，拒绝缺少观看或超出协商范围的结果。媒体与命令沿用同一权限和原到期时间。原工厂、站点票据和 NGD1 协议保持兼容。
- Linux `RemoteWorkspace` 负责 GTK 容器与样式；共享、授权、解码和输入保留现有模块。
- Apple `RemoteWorkspace.swift` 提供卡片和会话工具视图；`ClientModel`、传输存储与原生查看器继续持有状态。
- Android `RemoteCard`、`RemoteStage`、`RemoteTools` 负责展示；`RemoteSessionState` 保持原生连接、纹理与传输的生命周期。站点断线清理挂载在页面根部，不依赖连接面板是否可见。

## 验证范围

Windows 的 `remote-window` 回归使用内存位图检查新帧绘制前的像素、断开后的清屏、100% 至 200% 缩放下的全屏边界和鼠标坐标。2026-12-25 另在 1920×1080 隔离桌面上向独立版和站点版窗口输入合成视频帧，分别检查了窗口和全屏下的连续移动、从最大化切换及断开恢复。此检查未覆盖两台物理电脑之间的采集、编码和网络传输。

此次隔离桌面检查还模拟了左、中、右键点击和仅观看状态下的输入，验证文件进度变化不会触发视频重绘。`remote-direct` 另用本机 TLS 连接检查授权收窄、无效授权拒绝、鼠标移动与点击、连续上传下载及文件内容。两项检查分别覆盖窗口和传输，未在远端物理桌面执行点击。

2026-12-24 的跨平台构建和验证记录见[当前进度](REFACTOR_CURRENT.zh-CN.md)。平台构建不替代移动真机、物理桌面、弱网与长期运行验收。
