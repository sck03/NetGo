package org.netgo.client

import androidx.compose.foundation.layout.Box
import androidx.compose.material3.*
import androidx.compose.runtime.*

internal const val VIEW = 1
private val options = listOf(2 to "键鼠与触控", 4 to "播放对方声音", 8 to "文本剪贴板", 16 to "上传文件", 32 to "下载文件")

@Composable
internal fun ViewerPermissions(value: Int, enabled: Boolean, available: Int = 63, change: (Int) -> Unit) {
    val allowed = remember(available) { options.filter { (bit, _) -> available and bit != 0 } }
    if (allowed.isEmpty()) { Text("此电脑仅允许观看"); return }
    var expanded by remember(available) { mutableStateOf(false) }
    Box {
        OutlinedButton(enabled = enabled, onClick = { expanded = true }) {
            Text(if (value == VIEW) "本次权限 · 仅观看" else "本次权限 · 观看及 ${Integer.bitCount(value) - 1} 项")
        }
        DropdownMenu(expanded = enabled && expanded, onDismissRequest = { expanded = false }) {
            DropdownMenuItem(text = { Text("恢复仅观看") }, onClick = { change(VIEW); expanded = false })
            allowed.forEach { (bit, label) ->
                DropdownMenuItem(text = { Text(label) }, onClick = { change(value xor bit) },
                    leadingIcon = { Checkbox(checked = value and bit != 0, onCheckedChange = null) })
            }
        }
    }
}
