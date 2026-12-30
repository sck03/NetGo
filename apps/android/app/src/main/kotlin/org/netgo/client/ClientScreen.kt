package org.netgo.client

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

private enum class Destination(val label: String, val icon: Int) {
    DEVICES("设备", R.drawable.ic_devices),
    NETWORK("网络", R.drawable.ic_network),
    FILES("传输", R.drawable.ic_files),
    DEVICE("我的", R.drawable.ic_identity)
}

@Composable internal fun ClientScreen(
    model: ClientViewModel,
    picker: DocumentPicker,
    hasSite: Boolean,
    deviceContent: @Composable (() -> Unit) -> Unit,
    siteContent: @Composable () -> Unit
) {
    val context = LocalContext.current
    val message by viewerMessage.collectAsState()
    val session = model.remote
    val tabs = remember(hasSite) { Destination.entries.filter { hasSite || it != Destination.NETWORK } }
    var current by rememberSaveable { mutableStateOf(Destination.DEVICES) }
    val pages = rememberSaveableStateHolder()
    BackHandler(session != null || current != Destination.DEVICES) {
        if (session != null) model.closeRemote() else current = Destination.DEVICES
    }
    Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
        if (session != null) {
            key(session) { RemoteScreen(session, picker, onReconnect = { model.reconnectRemote() }, onClose = { model.closeRemote() }) }
        } else BoxWithConstraints(Modifier.safeDrawingPadding().imePadding().fillMaxSize()) {
            val wide = maxWidth >= 700.dp
            Row(Modifier.fillMaxSize()) {
                if (wide) NavigationRail(windowInsets = WindowInsets(0)) {
                    for (tab in tabs) NavigationRailItem(
                        selected = current == tab, onClick = { current = tab },
                        icon = { Icon(painterResource(tab.icon), null) }, label = { Text(tab.label) }
                    )
                }
                Column(Modifier.weight(1f).fillMaxHeight()) {
                    pages.SaveableStateProvider(current.name) {
                        Column(Modifier.weight(1f).fillMaxWidth()
                            .padding(horizontal = if (wide) 24.dp else 16.dp).padding(top = 16.dp), horizontalAlignment = Alignment.CenterHorizontally,
                            verticalArrangement = Arrangement.spacedBy(16.dp)) {
                            val panel = Modifier.widthIn(max = if (current == Destination.DEVICES) 1120.dp else 760.dp).fillMaxWidth()
                            Column(panel) {
                                Text(if (hasSite) "NetGo" else "NetGo Remote",
                                    color = MaterialTheme.colorScheme.primary, style = MaterialTheme.typography.labelLarge)
                                Text(current.label, style = MaterialTheme.typography.headlineMedium)
                            }
                            if (message.isNotEmpty()) Surface(panel, shape = MaterialTheme.shapes.medium,
                                color = MaterialTheme.colorScheme.surfaceContainerHigh) {
                                Text(message, Modifier.padding(12.dp), maxLines = 3, style = MaterialTheme.typography.bodyMedium,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                            if (current == Destination.DEVICES) {
                                deviceContent { if (hasSite) current = Destination.NETWORK }
                            } else ClientPage {
                                when (current) {
                                Destination.NETWORK -> siteContent()
                                Destination.FILES -> RemoteCard("文件传输", "上次会话的任务和保存在本机的下载文件", panel) {
                                    model.lastTransfers?.let { TransferRows(it) }
                                    RemoteDownloadsView(remember { RemoteDownloads.shared(context) }, picker)
                                }
                                else -> RemoteCard("本机设备码", "供对方核对本次连接的设备身份", panel) {
                                    val ready by DirectIdentityStore.ready.collectAsState()
                                    val status by DirectIdentityStore.status.collectAsState()
                                    LaunchedEffect(context) {
                                        withContext(Dispatchers.IO) { DirectIdentityStore.initialize(context.applicationContext) }
                                    }
                                    if (ready) SelectionContainer { Text(remember { NativeRemote.deviceCodeNative() }, style = MaterialTheme.typography.headlineSmall, color = MaterialTheme.colorScheme.primary) }
                                    else Text(status)
                                    HorizontalDivider()
                                    Text("默认申请键鼠、声音、剪贴板和双向文件权限，可在连接前调整。实际权限以对方授权和平台能力为准。")
                                }
                                }
                            }
                        }
                    }
                    if (!wide) NavigationBar(windowInsets = WindowInsets(0)) {
                        for (tab in tabs) NavigationBarItem(
                            selected = current == tab, onClick = { current = tab },
                            icon = { Icon(painterResource(tab.icon), null) }, label = { Text(tab.label) }
                        )
                    }
                }
            }
        }
    }
}


@Composable internal fun ClientPage(content: @Composable ColumnScope.() -> Unit) {
    Column(Modifier.widthIn(max = 760.dp).fillMaxSize().verticalScroll(rememberScrollState())
        .padding(bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(16.dp), content = content)
}

@Composable internal fun InvitationCard(model: ClientViewModel) {
    RemoteCard("使用邀请连接", "直连电脑，无需站点账号") { DirectPanel(model) }
}
