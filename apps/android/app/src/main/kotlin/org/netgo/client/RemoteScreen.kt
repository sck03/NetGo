package org.netgo.client

import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.BackHandler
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
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import org.json.JSONObject

@Composable internal fun RemoteScreen(state: RemoteSessionState, picker: DocumentPicker, onReconnect: () -> Unit, onClose: () -> Unit) {
    val message by viewerMessage.collectAsState()
    var toolsOpen by androidx.compose.runtime.saveable.rememberSaveable { mutableStateOf(false) }
    var confirmingEnd by remember { mutableStateOf(false) }
    var viewportRevision by remember { mutableIntStateOf(0) }
    val view = LocalView.current
    LaunchedEffect(state.finished) {
        if (state.finished) { toolsOpen = false; confirmingEnd = false }
    }
    DisposableEffect(view, state.finished) {
        val previous = view.keepScreenOn
        view.keepScreenOn = !state.finished
        onDispose { view.keepScreenOn = previous }
    }
    BackHandler {
        NativeRemote.releaseCurrentInput()
        when {
            toolsOpen -> toolsOpen = false
            state.finished -> onClose()
            else -> confirmingEnd = true
        }
    }
    BoxWithConstraints(Modifier.fillMaxSize().background(Color(0xFF111827)).safeDrawingPadding().imePadding()) {
        if (!state.finished) RemoteStage(state, Modifier.fillMaxSize(), !toolsOpen, viewportRevision)
        Surface(Modifier.align(Alignment.TopCenter).padding(8.dp).widthIn(max = 520.dp),
            shape = RoundedCornerShape(24.dp), tonalElevation = 6.dp,
            color = MaterialTheme.colorScheme.surface.copy(alpha = 0.96f)) {
        Row(Modifier.padding(horizontal = 12.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Column(Modifier.weight(1f, fill = false)) {
                val label = when (state.phase) {
                    RemotePhase.CONNECTING -> if (state.direct) "正在连接 · 独立直连" else "正在连接 · 站点连接"
                    RemotePhase.CONNECTED -> if (state.capabilities == VIEW) "仅观看" else "已连接 · 按本次授权操作"
                    RemotePhase.ENDED -> "远程会话已结束"
                    RemotePhase.FAILED -> "远程会话异常结束"
                }
                Text(label, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                if (state.phase == RemotePhase.CONNECTED && !toolsOpen) Text(
                    if (state.capabilities and ClientContract.input == 0) "双指缩放与平移画面"
                    else if (state.trackpad) "触控板 · 单指移动，轻点单击" else "直接触控 · 轻点定位，滑动拖动",
                    style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            if (!state.finished) TextButton(onClick = { NativeRemote.releaseCurrentInput(); toolsOpen = !toolsOpen }) { Text(if (toolsOpen) "收起控制中心" else "控制中心") }
            if (state.finished) Button(onClick = onClose) { Text("返回") }
        }
        }
        if (state.finished) {
            Column(Modifier.align(Alignment.Center).padding(24.dp).widthIn(max = 440.dp),
                horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(16.dp)) {
                Text(state.endReason, style = MaterialTheme.typography.bodyMedium, color = Color.White)
                Button(onClick = onReconnect) { Text("重新连接") }
                TextButton(onClick = onClose) { Text("返回设备列表") }
            }
        } else if (toolsOpen) {
            val wide = maxWidth >= 700.dp || maxWidth > maxHeight * 1.6f
            RemoteTools(state, picker, onFit = { NativeRemote.releaseCurrentInput(); viewportRevision++ },
                onClose = { NativeRemote.releaseCurrentInput(); confirmingEnd = true }, modifier = Modifier
                .align(if (wide) Alignment.CenterEnd else Alignment.BottomCenter)
                .padding(top = 76.dp, bottom = 32.dp, start = 10.dp, end = 10.dp)
                .width(if (wide) minOf(340.dp, maxWidth * 0.48f) else maxWidth)
                .heightIn(max = (maxHeight - 108.dp).coerceAtLeast(80.dp))
                .verticalScroll(rememberScrollState()))
        }
        if (!state.finished && message.isNotEmpty()) Surface(Modifier.align(Alignment.BottomCenter).fillMaxWidth(),
            color = MaterialTheme.colorScheme.surface.copy(alpha = 0.96f)) {
            Text(message, Modifier.padding(horizontal = 12.dp, vertical = 4.dp),
                style = MaterialTheme.typography.bodySmall, maxLines = 2)
        }
    }
    if (confirmingEnd) AlertDialog(onDismissRequest = { confirmingEnd = false },
        title = { Text("结束观看？") },
        text = { Text("远程连接和正在进行的文件传输将停止，已下载的文件会保留。") },
        confirmButton = { TextButton(onClick = { confirmingEnd = false; onClose() }) { Text("结束观看") } },
        dismissButton = { TextButton(onClick = { confirmingEnd = false }) { Text("继续观看") } })
}

@Composable private fun RemoteStage(state: RemoteSessionState, modifier: Modifier, interactive: Boolean, viewportRevision: Int) {
    Box(modifier) {
        BoxWithConstraints(Modifier.fillMaxSize().clip(RoundedCornerShape(16.dp)).background(Color(0xFF111827))) {
            val width = minOf(maxWidth, maxHeight * state.videoRatio)
            AndroidView(modifier = Modifier.width(width).aspectRatio(state.videoRatio).align(Alignment.Center),
                onRelease = { it.release() }, factory = { RemoteDisplay(it, state) },
                update = {
                    it.setTrackpad(state.trackpad)
                    it.setSensitivity(state.inputPreferences.pointerSensitivity, state.inputPreferences.scrollSensitivity)
                    it.setInputEnabled(interactive)
                    it.resetViewport(viewportRevision)
                })
        }
        if (state.phase == RemotePhase.CONNECTING) Column(Modifier.align(Alignment.Center).padding(24.dp),
            horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp)) {
            CircularProgressIndicator()
            Text("正在连接，请等待远端确认", color = Color.White, style = MaterialTheme.typography.bodyMedium)
        }
        if (state.videoStats.isNotEmpty()) Text(state.videoStats, Modifier.align(Alignment.BottomStart).padding(10.dp),
            style = MaterialTheme.typography.labelSmall, color = Color.White)
    }
}

@Composable private fun RemoteTools(state: RemoteSessionState, picker: DocumentPicker, onFit: () -> Unit, onClose: () -> Unit, modifier: Modifier) = with(state) {
    var tab by androidx.compose.runtime.saveable.rememberSaveable { mutableIntStateOf(0) }
    val tabs = buildList {
        if (capabilities and ClientContract.input != 0) add(0 to "键鼠")
        if (capabilities and ClientContract.clipboard != 0) add(1 to "剪贴板")
        if (capabilities and (ClientContract.upload or ClientContract.download) != 0) add(2 to "文件")
    }
    val selectedTab = tabs.indexOfFirst { it.first == tab }.coerceAtLeast(0)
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
    RemoteCard("控制中心", summary, modifier) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedButton(onClick = onFit, modifier = Modifier.weight(1f)) { Text("适应屏幕") }
            OutlinedButton(onClick = onClose, modifier = Modifier.weight(1f),
                colors = ButtonDefaults.outlinedButtonColors(contentColor = MaterialTheme.colorScheme.error)) { Text("结束观看") }
        }
        RemotePictureSettings(state)
        if (capabilities and ClientContract.input != 0) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Text(if (trackpad) "操控模式 · 触控板" else "操控模式 · 直接触控", Modifier.weight(1f))
                Switch(checked = trackpad, onCheckedChange = { NativeRemote.releaseCurrentInput(); trackpad = it })
            }
            Text(if (trackpad) "滑动移动指针，轻点单击，长按后拖动。双指滚动，捏合缩放，放大后双指平移。" else "轻点定位并单击，滑动或长按后拖动。双指滚动，捏合缩放，放大后双指平移。",
                style = MaterialTheme.typography.bodySmall)
            TextButton(onClick = { NativeRemote.releaseCurrentInput() }) { Text("释放所有按键") }
            RemoteInputSettings(inputPreferences)
        }
        if (tabs.isNotEmpty()) PrimaryTabRow(selectedTabIndex = selectedTab) {
            tabs.forEachIndexed { index, (id, title) ->
                Tab(selected = selectedTab == index, onClick = { NativeRemote.releaseCurrentInput(); tab = id }, text = { Text(title) })
            }
        }
        when (tabs.getOrNull(selectedTab)?.first) {
            0 -> {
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
                if (capabilities and ClientContract.upload != 0) OutlinedButton(modifier = Modifier.fillMaxWidth(), enabled = !uploadPending,
                    onClick = { transfers.selectUpload { picker.openDocument { upload.launch(arrayOf("*/*")) } } }) { Text("上传文件") }
                if (capabilities and ClientContract.download != 0) OutlinedButton(modifier = Modifier.fillMaxWidth(), enabled =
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
