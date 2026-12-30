package org.netgo.client

// These are wire virtual keys, not Android key codes. Keep host conventions
// separate from the physical keyboard mapping and from the viewer layout.
internal enum class RemotePlatform(val label: String) {
    WINDOWS("Windows"), MAC("macOS"), LINUX("Linux");

    fun supports(code: Int) = this != MAC || code !in KeyContract.macUnsupportedKeys

    val quickActions: List<RemoteShortcut> get() = when (this) {
        WINDOWS -> KeyContract.windowsQuick
        MAC -> KeyContract.macQuick
        LINUX -> KeyContract.linuxQuick
    }

    val shortcuts: List<RemoteShortcut> by lazy {
        val editing = if (this == MAC) KeyContract.sharedMacEditing else KeyContract.sharedEditing
        val system = when (this) {
            WINDOWS -> KeyContract.windowsSystem
            MAC -> KeyContract.macSystem
            LINUX -> KeyContract.linuxSystem
        }
        editing + quickActions + system + KeyContract.sharedSystem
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
    return (if (trackpad) "单指移动指针，轻点单击，长按后拖动。点“右键”在当前指针位置单击。"
        else "轻点定位并单击，滑动拖动。先选“右键”，再轻点画面指定位置。") + "原始比例下双指滚动，" + viewport
}
