package org.netgo.client

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp

@Composable internal fun RemoteSessionActions(state: RemoteSessionState, onKeyboard: () -> Unit, onFit: () -> Unit) {
    val input = state.capabilities and ClientContract.input != 0
    Row(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 8.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        if (input) {
            TextButton(onClick = onKeyboard) { Text("键盘") }
            TextButton(onClick = {
                NativeRemote.releaseCurrentInput()
                state.trackpad = !state.trackpad
            }) { Text(if (state.trackpad) "触控板" else "直接触控") }
            TextButton(onClick = {
                NativeRemote.releaseCurrentInput()
                if (state.remote?.click(2) != true) viewerMessage.value = "操作尚未发送，请重试"
            }) { Text("右键") }
        }
        TextButton(onClick = onFit) { Text("适应屏幕") }
    }
}
