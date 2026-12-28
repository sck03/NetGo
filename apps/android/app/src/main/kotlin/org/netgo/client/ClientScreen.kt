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
    DEVICES("远程连接", R.drawable.ic_devices),
    NETWORK("站点网络", R.drawable.ic_network),
    FILES("文件", R.drawable.ic_files),
    DEVICE("本机", R.drawable.ic_identity)
}

@Composable internal fun ClientScreen(
    model: ClientViewModel,
    picker: DocumentPicker,
    hasSite: Boolean,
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
            key(session) { RemoteScreen(session, picker) { model.closeRemote() } }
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
                        Column(Modifier.weight(1f).fillMaxWidth().verticalScroll(rememberScrollState())
                            .padding(if (wide) 24.dp else 16.dp), horizontalAlignment = Alignment.CenterHorizontally,
                            verticalArrangement = Arrangement.spacedBy(16.dp)) {
                            val panel = Modifier.widthIn(max = 760.dp).fillMaxWidth()
                            Column(panel) {
                                Text(if (hasSite) "NetGo" else "NetGo Remote",
                                    color = MaterialTheme.colorScheme.primary, style = MaterialTheme.typography.labelLarge)
                                Text(current.label, style = MaterialTheme.typography.headlineMedium)
                            }
                            if (message.isNotEmpty()) Surface(panel, shape = MaterialTheme.shapes.medium,
                                color = MaterialTheme.colorScheme.surfaceContainerHigh) {
                                Text(message, Modifier.padding(12.dp), style = MaterialTheme.typography.bodyMedium,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                            when (current) {
                                Destination.DEVICES -> RemoteCard("使用邀请连接", "可直接连接，无需站点账号", panel) { DirectPanel(model) }
                                Destination.NETWORK -> siteContent()
                                Destination.FILES -> RemoteCard("已下载文件", modifier = panel) {
                                    RemoteDownloadsView(remember { RemoteDownloads.shared(context) }, picker)
                                }
                                Destination.DEVICE -> RemoteCard("本机设备码", "供对方核对本次连接的设备身份", panel) {
                                    val ready by DirectIdentityStore.ready.collectAsState()
                                    val status by DirectIdentityStore.status.collectAsState()
                                    LaunchedEffect(context) {
                                        withContext(Dispatchers.IO) { DirectIdentityStore.initialize(context.applicationContext) }
                                    }
                                    if (ready) SelectionContainer { Text(remember { NativeRemote.deviceCodeNative() }, style = MaterialTheme.typography.headlineSmall, color = MaterialTheme.colorScheme.primary) }
                                    else Text(status)
                                    HorizontalDivider()
                                    Text("默认仅观看。每次连接前可单独请求键鼠、声音、剪贴板与文件权限。")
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
