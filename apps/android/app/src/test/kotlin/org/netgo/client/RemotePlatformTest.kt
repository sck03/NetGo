package org.netgo.client

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class RemotePlatformTest {
    @Test fun resolvesDirectoryNamesAndDirectConnectionDefault() {
        for (name in listOf("mac", "macOS", "darwin")) assertEquals(RemotePlatform.MAC, RemotePlatform.fromName(name))
        assertEquals(RemotePlatform.LINUX, RemotePlatform.fromName("LINUX"))
        for (name in listOf("", "windows", "unknown")) assertEquals(RemotePlatform.WINDOWS, RemotePlatform.fromName(name))
    }

    @Test fun usesTheRemoteSystemsModifierAndWindowActions() {
        fun codes(platform: RemotePlatform, action: String) = platform.shortcuts.single { it.label.startsWith(action) }.codes
        assertEquals(listOf(91, 67), codes(RemotePlatform.MAC, "复制"))
        assertEquals(listOf(91, 86), codes(RemotePlatform.MAC, "粘贴"))
        for (platform in listOf(RemotePlatform.WINDOWS, RemotePlatform.LINUX)) {
            assertEquals(listOf(162, 67), codes(platform, "复制"))
            assertEquals(listOf(162, 86), codes(platform, "粘贴"))
            assertEquals(listOf(164, 115), codes(platform, "关闭窗口"))
        }
        assertEquals(listOf(91, 87), codes(RemotePlatform.MAC, "关闭窗口"))
        assertEquals(listOf(91, 9), codes(RemotePlatform.MAC, "切换应用"))
        assertEquals(listOf(162, 91, 70), codes(RemotePlatform.MAC, "全屏"))
        assertEquals(listOf(162, 160, 27), codes(RemotePlatform.WINDOWS, "任务管理器"))
        for (platform in RemotePlatform.entries) {
            assertEquals(2, platform.quickActions.size)
            assertTrue(platform.quickActions.first().label.startsWith("显示桌面"))
            assertTrue(platform.quickActions.last().label.startsWith("窗口"))
            assertTrue(platform.shortcuts.all { it.codes.all(platform::supports) })
        }
    }

    @Test fun viewOnlyHelpDescribesLocalViewportGestures() {
        for (trackpad in listOf(false, true)) {
            val help = remoteGestureHelp(trackpad, input = false)
            assertTrue(help.contains("捏合缩放"))
            assertTrue(help.contains("双指平移"))
            assertFalse(help.contains("滚动"))
            assertFalse(help.contains("单击"))
        }
    }
}
