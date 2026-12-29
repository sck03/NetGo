package org.netgo.client

import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.Alignment
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import org.json.JSONObject

@Composable internal fun RemoteScreen(state: RemoteSessionState, picker: DocumentPicker, onClose: () -> Unit) {
    val message by viewerMessage.collectAsState()
    var toolsOpen by androidx.compose.runtime.saveable.rememberSaveable { mutableStateOf(false) }
    Column(Modifier.fillMaxSize().safeDrawingPadding().imePadding().padding(10.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text("远程会话", style = MaterialTheme.typography.titleLarge)
                val label = when (state.phase) {
                    RemotePhase.CONNECTING -> if (state.direct) "正在连接 · 独立直连" else "正在连接 · 站点连接"
                    RemotePhase.CONNECTED -> if (state.capabilities == VIEW) "仅观看" else "已连接 · 按本次授权操作"
                    RemotePhase.ENDED -> "远程会话已结束"
                    RemotePhase.FAILED -> "远程会话异常结束"
                }
                Text(label, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            if (!state.finished) TextButton(onClick = { NativeRemote.releaseCurrentInput(); toolsOpen = !toolsOpen }) { Text(if (toolsOpen) "收起" else "工具") }
            if (state.finished) Button(onClick = onClose) { Text("返回") }
            else OutlinedButton(onClick = onClose, colors = ButtonDefaults.outlinedButtonColors(contentColor = MaterialTheme.colorScheme.error)) { Text("结束观看") }
        }
        if (state.finished) {
            Text(state.endReason, style = MaterialTheme.typography.bodyMedium)
            return@Column
        }
        BoxWithConstraints(Modifier.weight(1f).fillMaxWidth()) {
            if (maxWidth >= 700.dp || maxWidth > maxHeight * 1.6f) {
                val toolWidth = minOf(320.dp, maxWidth * 0.48f)
                Row(Modifier.fillMaxSize(), horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                    RemoteStage(state, Modifier.weight(1f).fillMaxHeight())
                    if (toolsOpen) RemoteTools(state, picker, Modifier.width(toolWidth)
                        .fillMaxHeight().verticalScroll(rememberScrollState()))
                }
            } else {
                val toolHeight = minOf(260.dp, maxHeight * 0.5f)
                Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    RemoteStage(state, Modifier.weight(1f).fillMaxWidth())
                    if (toolsOpen) RemoteTools(state, picker, Modifier.fillMaxWidth().heightIn(max = toolHeight)
                        .verticalScroll(rememberScrollState()))
                }
            }
        }
        if (message.isNotEmpty()) Text(message, style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 2)
    }
}

@Composable private fun RemoteStage(state: RemoteSessionState, modifier: Modifier) {
    Column(modifier, verticalArrangement = Arrangement.spacedBy(8.dp)) {
        BoxWithConstraints(Modifier.weight(1f).fillMaxWidth().clip(RoundedCornerShape(16.dp)).background(Color(0xFF111827))) {
            val width = minOf(maxWidth, maxHeight * state.videoRatio)
            AndroidView(modifier = Modifier.width(width).aspectRatio(state.videoRatio).align(Alignment.Center),
                onRelease = { it.release() }, factory = { RemoteDisplay(it, state) },
                update = { it.setTrackpad(state.trackpad) })
        }
        if (state.videoStats.isNotEmpty()) Text(state.videoStats, style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable private fun RemoteTools(state: RemoteSessionState, picker: DocumentPicker, modifier: Modifier) = with(state) {
    var tab by androidx.compose.runtime.saveable.rememberSaveable { mutableIntStateOf(0) }
    var input by textInput::value
    val textLimit = remember { NativeRemote.textLimitNative() }
    var showFiles by remember(capabilities and ClientContract.download) { mutableStateOf(false) }
    val uploadPending by transfers.uploadPending.collectAsState()
    val downloadPending by transfers.downloadPending.collectAsState()
    val upload = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        picker.documentPickerActive = false
        transfers.uploadSelected(uri)
    }
    val summary = when {
        phase != RemotePhase.CONNECTED -> "连接建立后可使用已授权工具"
        capabilities == VIEW -> "本次仅观看"
        else -> "已授权 · 观看及 ${Integer.bitCount(capabilities) - 1} 项"
    }
    RemoteCard("会话工具", summary, modifier) {
        if (capabilities and ClientContract.input != 0) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Text("触控板模式", Modifier.weight(1f))
                Switch(checked = trackpad, onCheckedChange = { trackpad = it })
            }
            Text(if (trackpad) "滑动移动指针，轻点单击，双指滚动" else "轻点定位，按住拖动，双指滚动",
                style = MaterialTheme.typography.bodySmall)
            TextButton(onClick = { NativeRemote.releaseCurrentInput() }) { Text("释放所有按键") }
        }
        PrimaryTabRow(selectedTabIndex = tab) {
            listOf("键鼠", "剪贴板", "文件").forEachIndexed { index, title ->
                Tab(selected = tab == index, onClick = { NativeRemote.releaseCurrentInput(); tab = index }, text = { Text(title) })
            }
        }
        when (tab) {
            0 -> {
                if (phase == RemotePhase.CONNECTED && capabilities and ClientContract.input == 0) Text("本次未授予键鼠权限。", style = MaterialTheme.typography.bodySmall)
                val tooLong = remember(input.text) { input.text.toByteArray(Charsets.UTF_8).size > textLimit }
                OutlinedTextField(input, enabled = capabilities and ClientContract.input != 0, onValueChange = { input = it },
                    isError = tooLong, label = { Text("发送文字") }, modifier = Modifier.fillMaxWidth())
                Text("每次最多 $textLimit UTF-8 字节", style = MaterialTheme.typography.labelSmall)
                Button(enabled = !textInput.pending && capabilities and ClientContract.input != 0 && input.composition == null && input.text.isNotEmpty() && !tooLong,
                    onClick = { textInput.send(remote) }) { Text(if (textInput.pending) "等待输入结果…" else "发送文字") }
                RemoteInputBar(remote, capabilities and ClientContract.input != 0)
            }
            1 -> {
                OutlinedButton(modifier = Modifier.fillMaxWidth(), enabled = capabilities and ClientContract.clipboard != 0, onClick = {
                    val manager = context.getSystemService(android.content.ClipboardManager::class.java)
                    val text = manager.primaryClip?.getItemAt(0)?.coerceToText(context)?.toString() ?: ""
                    remote?.command(JSONObject().put("action", "clipboard.set").put("text", text))
                }) { Text("发送本机剪贴板") }
                OutlinedButton(modifier = Modifier.fillMaxWidth(), enabled = capabilities and ClientContract.clipboard != 0,
                    onClick = { remote?.command(JSONObject().put("action", "clipboard.get")) }) { Text("获取远端剪贴板") }
            }
            2 -> {
                OutlinedButton(modifier = Modifier.fillMaxWidth(), enabled = capabilities and ClientContract.upload != 0 && !uploadPending,
                    onClick = { transfers.selectUpload { picker.openDocument { upload.launch(arrayOf("*/*")) } } }) { Text("上传文件") }
                OutlinedButton(modifier = Modifier.fillMaxWidth(), enabled = capabilities and ClientContract.download != 0 &&
                    !downloadPending && !listing, onClick = { listFiles(); showFiles = true }) { Text("浏览远端文件") }
                if (showFiles) AlertDialog(onDismissRequest = { showFiles = false },
                    title = { Text("选择下载文件") },
                    text = {
                        when {
                            listing -> LinearProgressIndicator(Modifier.fillMaxWidth())
                            files.isEmpty() -> Text("此页没有可下载的文件")
                            else -> androidx.compose.foundation.lazy.LazyColumn(Modifier.heightIn(max = 360.dp)) {
                                items(files.size) { index ->
                                    val name = files[index]
                                    TextButton(onClick = { showFiles = false; transfers.download(name) }) { Text(name) }
                                }
                            }
                        }
                    },
                    confirmButton = {
                        if (nextAfter.isNotEmpty()) TextButton(onClick = { listFiles(nextAfter) }) { Text("下一页") }
                    },
                    dismissButton = { TextButton(onClick = { showFiles = false }) { Text("关闭") } })
                if (uploadPending || downloadPending) {
                    OutlinedButton(onClick = { cancelTransfer() }) { Text("取消全部传输") }
                }
                TransferRows(queue) { cancelTransfer(it) }
                RemoteDownloadsView(remember { RemoteDownloads.shared(context) }, picker)
            }
        }
    }
}
