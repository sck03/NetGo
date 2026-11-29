package org.netgo.client

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp

@Composable internal fun RemoteInputBar(remote: NativeRemote?, enabled: Boolean) {
    var keys by remember { mutableStateOf(false) }
    fun submit(action: (NativeRemote) -> Boolean) {
        if (remote == null || !action(remote)) NetGoRuntime.message.value = "操作尚未发送，请重试"
    }
    Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        OutlinedButton(enabled = enabled, onClick = { submit { it.click(2) } }) { Text("右键") }
        OutlinedButton(enabled = enabled, onClick = { submit { it.wheel(120) } }) { Text("向上滚动") }
        OutlinedButton(enabled = enabled, onClick = { submit { it.wheel(-120) } }) { Text("向下滚动") }
        Box {
            OutlinedButton(enabled = enabled, onClick = { keys = true }) { Text("按键与快捷键") }
            DropdownMenu(expanded = keys && enabled, onDismissRequest = { keys = false }) {
                for ((label, codes) in listOf(
                    "退格" to intArrayOf(8), "回车" to intArrayOf(13), "Esc" to intArrayOf(27), "Tab" to intArrayOf(9),
                    "删除" to intArrayOf(46), "全选" to intArrayOf(17, 65), "复制" to intArrayOf(17, 67),
                    "粘贴" to intArrayOf(17, 86), "切换窗口" to intArrayOf(18, 9), "系统键" to intArrayOf(91),
                    "左" to intArrayOf(37), "上" to intArrayOf(38), "右" to intArrayOf(39), "下" to intArrayOf(40)
                )) DropdownMenuItem(text = { Text(label) }, onClick = { keys = false; submit { it.key(*codes) } })
            }
        }
    }
}
