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
        TextButton(onClick = onKeyboard) { Text("键盘") }
        TextButton(modifier = Modifier.semantics {
            contentDescription = "切换操控模式"
            stateDescription = if (state.trackpad) "触控板" else "直接触控"
        }, onClick = {
            NativeRemote.releaseCurrentInput()
            state.trackpad = !state.trackpad
        }) { Text(if (state.trackpad) "触控板" else "直接触控") }
        TextButton(onClick = {
            NativeRemote.releaseCurrentInput()
            if (state.remote?.click(2) != true) viewerMessage.value = "操作尚未发送，请重试"
        }) { Text("右键") }
    }
    TextButton(onClick = onFit) { Text("适应屏幕") }
    TextButton(onClick = onHelp) { Text("操作指南") }
}
