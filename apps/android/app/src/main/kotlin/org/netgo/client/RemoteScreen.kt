package org.netgo.client

import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.Alignment
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import org.json.JSONObject

@Composable internal fun RemoteScreen(state: RemoteSessionState, picker: DocumentPicker, onClose: () -> Unit) = with(state) {
    val displayHeight = LocalConfiguration.current.screenHeightDp.dp * 0.6f
    var input by textInput::value
    val textLimit = remember { NativeRemote.textLimitNative() }
    var showFiles by remember(capabilities and 32) { mutableStateOf(false) }
    val uploadPending by transfers.uploadPending.collectAsState()
    val downloadPending by transfers.downloadPending.collectAsState()
    val upload = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        picker.documentPickerActive = false
        transfers.uploadSelected(uri)
    }
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        AndroidView(modifier = Modifier.width(minOf(maxWidth, displayHeight * videoRatio)).aspectRatio(videoRatio).align(Alignment.Center), onRelease = { it.release() }, factory = { viewContext ->
            RemoteDisplay(viewContext, state)
        })
    }
    if (videoStats.isNotEmpty()) Text(videoStats, style = MaterialTheme.typography.bodySmall)
    val tooLong = remember(input.text) { input.text.toByteArray(Charsets.UTF_8).size > textLimit }
    OutlinedTextField(input, enabled = capabilities and 2 != 0, onValueChange = { value ->
        input = value
    }, isError = tooLong,
       label = { Text("发送文字（每次最多 $textLimit UTF-8 字节）") }, modifier = Modifier.fillMaxWidth())
    OutlinedButton(enabled = !textInput.pending && capabilities and 2 != 0 && input.composition == null && input.text.isNotEmpty() && !tooLong,
        onClick = { textInput.send(remote) }) { Text(if (textInput.pending) "等待输入结果…" else "发送文字") }
    RemoteInputBar(remote, capabilities and 2 != 0)
    Row(horizontalArrangement=Arrangement.spacedBy(8.dp)) {
        OutlinedButton(enabled=capabilities and 8 != 0,onClick={val manager=context.getSystemService(android.content.ClipboardManager::class.java);val text=manager.primaryClip?.getItemAt(0)?.coerceToText(context)?.toString() ?: "";remote?.command(JSONObject().put("action","clipboard.set").put("text",text))}) { Text("发送剪贴板") }
        OutlinedButton(enabled=capabilities and 8 != 0,onClick={remote?.command(JSONObject().put("action","clipboard.get"))}) { Text("获取剪贴板") }
    }
    Row(horizontalArrangement=Arrangement.spacedBy(8.dp)) {
        OutlinedButton(enabled = capabilities and 16 != 0 && !uploadPending, onClick = {
            transfers.selectUpload { picker.openDocument { upload.launch(arrayOf("*/*")) } }
        }) { Text("上传文件") }
        Box {
            OutlinedButton(enabled = capabilities and 32 != 0 && !downloadPending, onClick = {
                if (remote?.command(JSONObject().put("action", "file.list")) == true) showFiles = true
            }) { Text("下载文件") }
            DropdownMenu(showFiles, onDismissRequest = { showFiles = false }) {
                files.forEach { name -> DropdownMenuItem(text = { Text(name) }, onClick = { showFiles = false; transfers.download(name) }) }
            }
        }
        OutlinedButton(enabled = capabilities != 0, onClick = state::cancelTransfer) { Text("取消传输") }
    }
    OutlinedButton(onClick = onClose) { Text("结束远程桌面") }
}
