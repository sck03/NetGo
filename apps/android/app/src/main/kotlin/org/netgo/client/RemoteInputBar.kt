package org.netgo.client

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp

@Composable internal fun RemotePlatformPicker(state: RemoteSessionState) {
    var expanded by remember { mutableStateOf(false) }
    Box {
        OutlinedButton(onClick = { state.releaseInput(); expanded = true }) {
            Text("远端系统 · ${state.keyboardPlatform.label}")
        }
        DropdownMenu(expanded = expanded, onDismissRequest = { expanded = false }) {
            RemotePlatform.entries.forEach { platform ->
                DropdownMenuItem(text = { Text(platform.label) }, onClick = {
                    state.releaseInput()
                    state.keyboardPlatform = platform
                    expanded = false
                })
            }
        }
    }
}

@Composable internal fun RemoteInputBar(state: RemoteSessionState) {
    var keys by remember { mutableStateOf(false) }
    val remote = state.remote
    val enabled = state.inputReady
    fun submit(action: (NativeRemote) -> Boolean) {
        if (remote == null || !action(remote)) state.viewerMessage.value = "操作尚未发送，请重试"
    }
    Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        OutlinedButton(enabled = enabled, onClick = { state.clickAtPointer(2) }) { Text("右键") }
        OutlinedButton(enabled = enabled, onClick = { state.clickAtPointer(3) }) { Text("中键") }
        OutlinedButton(enabled = enabled, onClick = { state.scrollAtPointer(120) }) { Text("向上滚动") }
        OutlinedButton(enabled = enabled, onClick = { state.scrollAtPointer(-120) }) { Text("向下滚动") }
        Box {
            OutlinedButton(enabled = enabled, onClick = { keys = true }) { Text("按键与快捷键") }
            DropdownMenu(expanded = keys && enabled, onDismissRequest = { keys = false }) {
                for (shortcut in state.keyboardPlatform.shortcuts) DropdownMenuItem(
                    text = { Text(shortcut.label) },
                    onClick = { keys = false; submit { it.key(*shortcut.codes.toIntArray()) } }
                )
            }
        }
    }
}
