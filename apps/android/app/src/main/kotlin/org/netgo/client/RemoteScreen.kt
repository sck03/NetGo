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
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import org.json.JSONObject

@Composable internal fun RemoteScreen(state: RemoteSessionState, picker: DocumentPicker, onReconnect: () -> Unit, onClose: () -> Unit) {
    val notice by state.viewerMessage.collectAsState()
    val message = state.inputFailure.ifEmpty { notice }
    var toolsOpen by androidx.compose.runtime.saveable.rememberSaveable { mutableStateOf(false) }
    var keyboardOpen by androidx.compose.runtime.saveable.rememberSaveable { mutableStateOf(false) }
    var actionsVisible by androidx.compose.runtime.saveable.rememberSaveable { mutableStateOf(true) }
    var confirmingEnd by remember { mutableStateOf(false) }
    var helpOpen by remember { mutableStateOf(false) }
    var viewportRevision by remember { mutableIntStateOf(0) }
    val view = LocalView.current
    val focus = LocalFocusManager.current
    val keyboard = LocalSoftwareKeyboardController.current
    fun closeKeyboard() { keyboardOpen = false; focus.clearFocus(); keyboard?.hide() }
    fun openKeyboard() { state.releaseInput(); toolsOpen = false; keyboardOpen = true }
    fun fit() { state.releaseInput(); viewportRevision++ }
    LaunchedEffect(state.inputReady) {
        if (!state.inputReady) closeKeyboard()
    }
    LaunchedEffect(state.finished) {
        if (state.finished) { toolsOpen = false; closeKeyboard(); confirmingEnd = false; helpOpen = false }
    }
    DisposableEffect(view, state.finished) {
        val previous = view.keepScreenOn
        view.keepScreenOn = !state.finished
        onDispose { view.keepScreenOn = previous }
    }
    BackHandler {
        state.releaseInput()
        when {
            helpOpen -> helpOpen = false
            keyboardOpen -> closeKeyboard()
            toolsOpen -> toolsOpen = false
            state.finished -> onClose()
            else -> confirmingEnd = true
        }
    }
    // The stage follows only cutouts/system bars, never the software keyboard.
    // Tool overlays can move above the IME without changing pointer geometry.
    BoxWithConstraints(Modifier.fillMaxSize().background(Color(0xFF111827))
        .windowInsetsPadding(WindowInsets.systemBars.union(WindowInsets.displayCutout))) {
        val wide = maxWidth >= 700.dp || maxWidth > maxHeight * 1.3f
        val compact = maxWidth < 420.dp
        if (!state.finished) RemoteStage(state, Modifier.fillMaxSize(), !toolsOpen && !keyboardOpen && !confirmingEnd && !helpOpen, viewportRevision)
        if (!keyboardOpen && (actionsVisible || toolsOpen || state.finished || state.phase == RemotePhase.CONNECTING)) Surface(Modifier.align(Alignment.TopCenter).padding(8.dp).widthIn(max = 600.dp),
            shape = RoundedCornerShape(24.dp), tonalElevation = 6.dp,
            color = MaterialTheme.colorScheme.surface.copy(alpha = 0.96f)) {
        Row(Modifier.padding(horizontal = 12.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(if (compact) 4.dp else 12.dp)) {
            Column(Modifier.weight(1f, fill = false)) {
                val label = when (state.phase) {
                    RemotePhase.CONNECTING -> if (state.direct) "正在连接 · 独立直连" else "正在连接 · 站点连接"
                    RemotePhase.CONNECTED -> when {
                        state.switching -> "正在切换屏幕 · 键鼠已暂停"
                        !state.hasFrame -> "等待首帧"
                        state.inputFailure.isNotEmpty() -> "部分输入未生效"
                        state.rightClickPending -> "轻点画面发送右键"
                        state.capabilities and ClientContract.input == 0 -> "仅观看 · 未授权键鼠"
                        toolsOpen || confirmingEnd || helpOpen -> "画面输入已暂停"
                        else -> {
                            val feedback = if (state.inputConfirmed) "已收到回执" else "键鼠已授权"
                            val mode = if (state.trackpad) "触控板" else "直接触控"
                            "$feedback · $mode"
                        }
                    }
                    RemotePhase.ENDED -> "远程会话已结束"
                    RemotePhase.FAILED -> "远程会话异常结束"
                }
                Text(label, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            if (!state.finished) {
                val toggleLabel = if (actionsVisible) "隐藏工具" else "显示工具"
                val controlLabel = if (toolsOpen) "完成" else "控制中心"
                TextButton(modifier = Modifier.semantics { contentDescription = toggleLabel }, onClick = {
                    state.releaseInput()
                    toolsOpen = false
                    actionsVisible = !actionsVisible
                }) { Text(if (!compact) toggleLabel else if (actionsVisible) "隐藏" else "显示") }
                TextButton(modifier = Modifier.semantics { contentDescription = controlLabel },
                    onClick = { state.releaseInput(); toolsOpen = !toolsOpen }) {
                    Text(if (compact && !toolsOpen) "控制" else controlLabel)
                }
                TextButton(onClick = { state.releaseInput(); confirmingEnd = true },
                    modifier = Modifier.semantics { contentDescription = "结束观看" }) {
                    Text("结束", color = MaterialTheme.colorScheme.error)
                }
            }
            if (state.finished) Button(onClick = onClose) { Text("返回") }
        }
        }
        if (!keyboardOpen && !actionsVisible && !toolsOpen && !state.finished && state.phase != RemotePhase.CONNECTING) {
            Surface(Modifier.align(Alignment.TopEnd).padding(8.dp), shape = RoundedCornerShape(24.dp),
                tonalElevation = 6.dp, color = MaterialTheme.colorScheme.surface.copy(alpha = 0.92f)) {
                TextButton(onClick = { state.releaseInput(); actionsVisible = true },
                    modifier = Modifier.sizeIn(minWidth = 48.dp, minHeight = 48.dp)) { Text("显示工具") }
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
            RemoteTools(state, picker, onFit = ::fit, onKeyboard = ::openKeyboard,
                onClose = { state.releaseInput(); confirmingEnd = true }, modifier = Modifier
                .align(if (wide) Alignment.CenterEnd else Alignment.BottomCenter)
                .padding(top = 64.dp, bottom = 8.dp, start = 10.dp, end = 10.dp)
                .width(if (wide) minOf(360.dp, maxWidth * 0.52f) else maxWidth)
                .heightIn(max = (if (wide) maxHeight - 72.dp else maxHeight * 0.72f).coerceAtLeast(80.dp))
                .verticalScroll(rememberScrollState()))
        }
        if (!state.finished && !toolsOpen && !keyboardOpen && actionsVisible) {
                if (message.isNotEmpty()) Surface(Modifier.align(Alignment.BottomCenter)
                    .padding(start = 8.dp, end = if (wide) 144.dp else 8.dp, top = 8.dp, bottom = if (wide) 8.dp else 64.dp)
                    .widthIn(max = 760.dp), shape = RoundedCornerShape(8.dp), color = Color.Black.copy(alpha = 0.7f)) {
                    Text(message, Modifier.padding(horizontal = 12.dp, vertical = 4.dp), color = Color.White,
                        style = MaterialTheme.typography.bodySmall, maxLines = 2)
                }
                Surface(Modifier.align(if (wide) Alignment.CenterEnd else Alignment.BottomCenter).padding(8.dp)
                    .widthIn(max = if (wide) 136.dp else 760.dp)
                    .heightIn(max = (maxHeight - 80.dp).coerceAtLeast(48.dp)),
                    shape = RoundedCornerShape(24.dp), tonalElevation = 6.dp,
                    color = MaterialTheme.colorScheme.surface.copy(alpha = 0.96f)) {
                    RemoteSessionActions(state, ::openKeyboard, ::fit, wide) { state.releaseInput(); helpOpen = true }
                }
        }
        if (!state.finished && keyboardOpen) BoxWithConstraints(Modifier.fillMaxSize().imePadding()) {
            RemoteKeyboardPanel(state, ::closeKeyboard, Modifier.align(Alignment.BottomCenter).padding(8.dp)
                .heightIn(max = (maxHeight - 16.dp).coerceAtLeast(80.dp)))
        }
    }
    if (helpOpen) AlertDialog(onDismissRequest = { helpOpen = false },
        title = { Text("操作指南 · " + if (state.trackpad) "触控板" else "直接触控") },
        text = { Text(remoteGestureHelp(state.trackpad, state.capabilities and ClientContract.input != 0) +
            "\n\n可隐藏工具以完整查看画面；点击右上角“显示工具”恢复。外接键鼠按远程电脑的系统布局使用。") },
        confirmButton = { TextButton(onClick = { helpOpen = false }) { Text("知道了") } })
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
                    it.setInputEnabled(interactive && !state.switching && state.hasFrame)
                    it.resetViewport(viewportRevision)
                })
        }
        if (state.phase == RemotePhase.CONNECTING || state.switching || !state.hasFrame) Column(Modifier.align(Alignment.Center).padding(24.dp),
            horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp)) {
            CircularProgressIndicator()
            Text(when {
                state.switching -> "正在切换屏幕"
                state.phase == RemotePhase.CONNECTING -> state.connectionMessage
                else -> "已连接，正在等待首帧"
            }, color = Color.White, style = MaterialTheme.typography.bodyMedium)
        }
    }
}

@Composable private fun RemoteTools(state: RemoteSessionState, picker: DocumentPicker, onFit: () -> Unit, onKeyboard: () -> Unit, onClose: () -> Unit, modifier: Modifier) = with(state) {
    val message by viewerMessage.collectAsState()
    var tab by androidx.compose.runtime.saveable.rememberSaveable { mutableIntStateOf(0) }
    val tabs = buildList {
        if (capabilities and ClientContract.input != 0) add(0 to "键鼠")
        if (capabilities and ClientContract.clipboard != 0) add(1 to "剪贴板")
        if (capabilities and (ClientContract.upload or ClientContract.download) != 0) add(2 to "文件")
    }
    val selectedTab = tabs.indexOfFirst { it.first == tab }.coerceAtLeast(0)
    var showFiles by remember(capabilities and ClientContract.download) { mutableStateOf(false) }
    val uploadPending by transfers.uploadPending.collectAsState()
    val downloadPending by transfers.downloadPending.collectAsState()
    val upload = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        picker.documentPickerActive = false
        transfers.uploadSelected(uri)
    }
    val summary = when {
        phase != RemotePhase.CONNECTED -> "连接建立后可使用已授权工具"
        capabilities and ClientContract.input == 0 -> "未授权键鼠 · 其他工具按本次授权开放"
        else -> "已授权 · 观看及 ${Integer.bitCount(capabilities) - 1} 项"
    }
    RemoteCard("控制中心", summary, modifier) {
        Text("控制中心打开时暂停画面键鼠输入；点“完成”返回操控。", style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant)
        if (inputFailure.isNotEmpty()) Text(inputFailure, color = MaterialTheme.colorScheme.error,
            style = MaterialTheme.typography.bodySmall, maxLines = 3)
        if (message.isNotEmpty()) Text(message, style = MaterialTheme.typography.bodySmall, maxLines = 3)
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedButton(onClick = onFit, modifier = Modifier.weight(1f)) { Text("适应屏幕") }
            OutlinedButton(onClick = onClose, modifier = Modifier.weight(1f),
                colors = ButtonDefaults.outlinedButtonColors(contentColor = MaterialTheme.colorScheme.error)) { Text("结束观看") }
        }
        RemotePictureSettings(state)
        if (videoStats.isNotEmpty()) Text(videoStats, style = MaterialTheme.typography.labelSmall)
        if (capabilities and ClientContract.input != 0) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Text(if (trackpad) "操控模式 · 触控板" else "操控模式 · 直接触控", Modifier.weight(1f))
                Switch(checked = trackpad, onCheckedChange = { state.releaseInput(); trackpad = it })
            }
            TextButton(onClick = { state.releaseInput() }) { Text("释放所有按键") }
            RemoteInputSettings(inputPreferences)
        }
        Text(remoteGestureHelp(trackpad, capabilities and ClientContract.input != 0), style = MaterialTheme.typography.bodySmall)
        if (tabs.isNotEmpty()) PrimaryTabRow(selectedTabIndex = selectedTab) {
            tabs.forEachIndexed { index, (id, title) ->
                Tab(selected = selectedTab == index, onClick = { state.releaseInput(); tab = id }, text = { Text(title) })
            }
        }
        when (tabs.getOrNull(selectedTab)?.first) {
            0 -> {
                Button(enabled = state.inputReady, onClick = onKeyboard) { Text("打开远程键盘") }
                RemotePlatformPicker(state)
                RemoteInputBar(state)
            }
            1 -> {
                OutlinedButton(modifier = Modifier.fillMaxWidth(), onClick = state::sendClipboard) { Text("发送本机剪贴板") }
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
