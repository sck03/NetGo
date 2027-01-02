package org.netgo.client

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.Alignment
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp

@Composable internal fun RemoteSessionActions(state: RemoteSessionState, onKeyboard: () -> Unit, onFit: () -> Unit,
                                             vertical: Boolean = false, onHelp: () -> Unit) {
    if (vertical) {
        Column(Modifier.verticalScroll(rememberScrollState()).padding(4.dp), horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(4.dp)) {
            RemoteActionButtons(state, onKeyboard, onFit, onHelp)
        }
    } else {
        Row(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 8.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            RemoteActionButtons(state, onKeyboard, onFit, onHelp)
        }
    }
}

@Composable private fun RemoteActionButtons(state: RemoteSessionState, onKeyboard: () -> Unit, onFit: () -> Unit, onHelp: () -> Unit) {
    val input = state.capabilities and ClientContract.input != 0
    if (input) {
        TextButton(enabled = state.inputReady, onClick = onKeyboard) { Text("键盘") }
        TextButton(modifier = Modifier.semantics {
            contentDescription = "切换操控模式"
            stateDescription = if (state.trackpad) "触控板" else "直接触控"
        }, onClick = {
            state.releaseInput()
            state.trackpad = !state.trackpad
        }) { Text(if (state.trackpad) "触控板" else "直接触控") }
        FilterChip(
            selected = state.rightClickPending, enabled = state.inputReady,
            onClick = {
                if (state.trackpad) state.clickAtPointer(2)
                else {
                    val arm = !state.rightClickPending
                    state.releaseInput()
                    state.rightClickPending = arm
                }
            },
            label = { Text(if (state.rightClickPending) "取消右键" else "右键") },
            modifier = Modifier.sizeIn(minWidth = 48.dp, minHeight = 48.dp)
        )
    }
    val picture = state.picture
    if (input && picture?.canSwitchDisplay == true && picture.displays.size > 1) {
        val current = picture.displays.indexOfFirst { it.id == picture.display }
        if (current >= 0) TextButton(enabled = state.inputReady && !state.picturePending, onClick = {
            state.configurePicture(display = picture.displays[(current + 1) % picture.displays.size].id)
        }) { Text("切屏 ${current + 1}/${picture.displays.size}") }
    }
    TextButton(onClick = onFit) { Text("适应屏幕") }
    if (state.capabilities and ClientContract.audio != 0) {
        TextButton(onClick = state::toggleSound) {
            Text(when {
                state.audioUnavailable -> "重试声音"
                state.muted -> "取消静音"
                else -> "静音"
            })
        }
    }
    if (input) {
        for (shortcut in state.keyboardPlatform.quickActions) {
            TextButton(enabled = state.inputReady, onClick = {
                state.releaseInput()
                if (state.remote?.key(*shortcut.codes.toIntArray()) != true) state.viewerMessage.value = "快捷键尚未发送，请重试"
            }) { Text(shortcut.label.substringBefore(" · ")) }
        }
    }
    TextButton(onClick = onHelp) { Text("操作指南") }
}
