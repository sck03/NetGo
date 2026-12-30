package org.netgo.client

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.unit.dp

// A separate overlay keeps typing reachable without scrolling through picture
// and file settings. Only the overlay follows the IME; the video stays in place.
@Composable internal fun RemoteKeyboardPanel(state: RemoteSessionState, onDismiss: () -> Unit, modifier: Modifier = Modifier) {
    val keyboard = LocalSoftwareKeyboardController.current
    val focus = remember { FocusRequester() }
    val message by viewerMessage.collectAsState()
    val enabled = state.capabilities and ClientContract.input != 0
    var value by state.textInput::value
    val limit = remember { NativeRemote.textLimitNative() }
    val tooLong = remember(value.text) { value.text.toByteArray(Charsets.UTF_8).size > limit }
    LaunchedEffect(Unit) { focus.requestFocus(); keyboard?.show() }
    DisposableEffect(Unit) { onDispose { keyboard?.hide(); NativeRemote.releaseCurrentInput() } }
    Surface(modifier.widthIn(max = 760.dp).fillMaxWidth(), shape = RoundedCornerShape(20.dp), tonalElevation = 8.dp) {
        Column(Modifier.verticalScroll(rememberScrollState()).padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                Text("远程键盘", style = MaterialTheme.typography.titleMedium)
                TextButton(onClick = onDismiss) { Text("完成") }
            }
            if (message.isNotEmpty()) Text(message, style = MaterialTheme.typography.bodySmall, maxLines = 3)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(value, onValueChange = { value = it }, enabled = enabled,
                    modifier = Modifier.weight(1f).focusRequester(focus), label = { Text("输入文字") },
                    isError = tooLong, maxLines = 3,
                    supportingText = { if (tooLong) Text("每次最多 $limit UTF-8 字节，请分段发送") })
                Button(enabled = enabled && !state.textInput.pending && value.composition == null && value.text.isNotEmpty() && !tooLong,
                    onClick = { state.textInput.send(state.remote) }) {
                    Text(if (state.textInput.pending) "等待…" else "发送")
                }
            }
            Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                for ((label, code) in listOf("Esc" to 27, "Tab" to 9, "退格" to 8, "回车" to 13)) {
                    OutlinedButton(enabled = enabled, onClick = {
                        if (state.remote?.key(code) != true) viewerMessage.value = "操作尚未发送，请重试"
                    }) { Text(label) }
                }
                TextButton(onClick = { NativeRemote.releaseCurrentInput() }) { Text("松键") }
            }
            RemotePlatformPicker(state)
            RemoteInputBar(state)
        }
    }
}
