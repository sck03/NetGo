package org.netgo.client

internal data class RemoteShortcut(val label: String, val codes: List<Int>)

// These are wire virtual keys, not Android key codes. Keep host conventions
// separate from the physical keyboard mapping and from the viewer layout.
internal enum class RemotePlatform(val label: String) {
    WINDOWS("Windows"), MAC("macOS"), LINUX("Linux");

    val shortcuts: List<RemoteShortcut> by lazy {
        fun key(label: String, vararg codes: Int) = RemoteShortcut(label, codes.toList())
        val modifier = if (this == MAC) 91 else 162
        val prefix = if (this == MAC) "⌘" else "Ctrl+"
        val editing = listOf(
            key("全选 · ${prefix}A", modifier, 65), key("复制 · ${prefix}C", modifier, 67),
            key("粘贴 · ${prefix}V", modifier, 86), key("撤销 · ${prefix}Z", modifier, 90)
        )
        val system = when (this) {
            WINDOWS -> listOf(
                key("显示桌面 · Win+D", 91, 68), key("窗口视图 · Win+Tab", 91, 9),
                key("切换窗口 · Alt+Tab", 164, 9), key("关闭窗口 · Alt+F4", 164, 115),
                key("任务管理器 · Ctrl+Shift+Esc", 162, 160, 27),
                key("恢复标签页 · Ctrl+Shift+T", 162, 160, 84), key("全屏 · F11", 122)
            )
            MAC -> listOf(
                key("显示桌面 · ⌘F3", 91, 114), key("窗口总览 · Ctrl+↑", 162, 38),
                key("切换应用 · ⌘Tab", 91, 9), key("关闭窗口 · ⌘W", 91, 87),
                key("强制退出面板 · ⌥⌘Esc", 164, 91, 27),
                key("恢复标签页 · ⇧⌘T", 160, 91, 84), key("全屏 · Ctrl+⌘F", 162, 91, 70)
            )
            LINUX -> listOf(
                key("显示桌面 · Super+D", 91, 68), key("窗口视图 · Super", 91),
                key("切换窗口 · Alt+Tab", 164, 9), key("关闭窗口 · Alt+F4", 164, 115),
                key("恢复标签页 · Ctrl+Shift+T", 162, 160, 84), key("全屏 · F11", 122)
            )
        }
        editing + system + listOf(
            key("退格", 8), key("回车", 13), key("Esc", 27), key("Tab", 9), key("删除", 46),
            key("左", 37), key("上", 38), key("右", 39), key("下", 40)
        )
    }

    companion object {
        fun fromName(value: String) = when (value.lowercase()) {
            "mac", "macos", "darwin" -> MAC
            "linux" -> LINUX
            else -> WINDOWS
        }
    }
}

internal fun remoteGestureHelp(trackpad: Boolean, input: Boolean = true): String {
    val viewport = "捏合缩放，放大后双指平移。"
    if (!input) return viewport
    return (if (trackpad) "单指移动指针，轻点单击，长按后拖动。" else "轻点定位并单击，滑动拖动。") +
        "右键请点底部工具条的“右键”。原始比例下双指滚动，" + viewport
}
