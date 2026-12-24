# 原生远程桌面界面

2026-12-24 的界面重构覆盖 Windows、Linux、macOS、Android 和 iOS，完整版与独立桌面入口共用远控组件。

## 交互参考

参考 [RustDesk 的桌面主页](https://github.com/rustdesk/rustdesk/blob/024d2def16a17e120197edcfcf7d0a4df330b253/flutter/lib/desktop/pages/desktop_home_page.dart)和[远控页面](https://github.com/rustdesk/rustdesk/blob/024d2def16a17e120197edcfcf7d0a4df330b253/flutter/lib/desktop/pages/remote_page.dart)的设备入口、会话工具与画面层级，以及 [Remmina](https://gitlab.com/Remmina/Remmina) 的 GTK 原生客户端方向。仅借鉴交互组织，界面代码由 NetGo 实现；不引入这些项目的运行库、协议或服务。

## 各平台布局

| 平台 | 连接与共享 | 远程会话 |
| --- | --- | --- |
| Windows | 左侧分开连接设备和共享此电脑；设备码位于页头；画质、映射和免确认授权集中在共享区 | 右侧自适应画面、空状态和工具栏；剪贴板与文件沿用独立工具窗口；DPI 缩放与系统高对比度支持 |
| Linux | 可滚动侧栏组织站点、直连、共享和授权；长说明换行，设备授权操作纵向排列，使用 GTK 主题颜色 | 右侧画面与结束观看按钮；剪贴板和文件可展开；画面与输入继续共用原坐标映射 |
| macOS / iPad 宽窗口 | 900 点以上使用连接侧栏和会话区；窄窗口按卡片纵向滚动 | 键鼠、剪贴板、文件使用分组工具；下载存储继续独立于会话 |
| iPhone / iPad 窄窗口 | 未连接时展示连接卡片；活动会话优先展示 | 保留停止观看、文字、鼠标与文件操作；系统键盘和原生文件选择器沿用平台行为 |
| Android 手机 / 平板 | 未连接时显示直连、站点与下载卡片；连接后进入独立会话页面 | 840 dp 以上工具置于右侧，其余尺寸置于画面下方；分组工具可滚动，文字输入避让软键盘 |

移动端仍仅作为控制端。连接前默认仅观看，其他权限按次选择；会话中操作按钮继续检查实际授权。

## 模块边界

- Windows `remote_window_ui` 负责布局、主题和绘制；窗口模块继续管理会话与输入。
- Linux `RemoteWorkspace` 负责 GTK 容器与样式；共享、授权、解码和输入保留现有模块。
- Apple `RemoteWorkspace.swift` 提供卡片和会话工具视图；`ClientModel`、传输存储与原生查看器继续持有状态。
- Android `RemoteCard`、`RemoteStage`、`RemoteTools` 负责展示；`RemoteSessionState` 保持原生连接、纹理与传输的生命周期。站点断线清理挂载在页面根部，不依赖连接面板是否可见。

## 验证范围

Windows 两个入口已构建，六项相关原生回归通过；Linux 两个入口的 GTK 启动检查及原生 30 项回归通过。Windows 隔离桌面检查邀请校验、840×630 客户区的最小窗口及 100%/150% 缩放；Linux Xvfb 截图核对侧栏和画面布局。Android APK、macOS 两种架构及 iOS 设备/模拟器构建成功，具体源码与工作流另记录于[当前进度](REFACTOR_CURRENT.zh-CN.md)。平台构建不替代移动真机、物理桌面、弱网与长期运行验收。
