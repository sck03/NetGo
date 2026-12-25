package org.netgo.client

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.lifecycle.ViewModelProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.Alignment
import androidx.compose.ui.unit.dp
import org.netgo.client.ui.theme.NetGoTheme

open class ViewerActivity : ComponentActivity(), DocumentPicker {
    internal open val model by lazy { ViewModelProvider(this)[ClientViewModel::class.java] }

    @Composable internal open fun ObserveSite() {}
    @Composable internal open fun SiteContent() {}

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent {
            NetGoTheme {
                ObserveSite()
                Screen(model, this@ViewerActivity) { SiteContent() }
            }
        }
    }
    override var documentPickerActive: Boolean
        get() = model.documentPickerActive
        set(value) { model.documentPickerActive = value }
    override fun openDocument(launch: () -> Unit) {
        documentPickerActive = true
        NativeRemote.releaseCurrentInput()
        try { launch() } catch (e: Exception) { documentPickerActive = false; throw e }
    }
    override fun onStop() {
        NativeRemote.releaseCurrentInput()
        if (!isChangingConfigurations && !documentPickerActive) model.closeRemote()
        super.onStop()
    }
}

@Composable private fun Screen(model: ClientViewModel, picker: DocumentPicker, siteContent: @Composable () -> Unit) {
    val context = androidx.compose.ui.platform.LocalContext.current
    val message by viewerMessage.collectAsState()
    val session = model.remote
    Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
        if (session != null) {
            key(session) { RemoteScreen(session, picker) { model.closeRemote() } }
        } else Column(Modifier.safeDrawingPadding().fillMaxSize().verticalScroll(rememberScrollState()).padding(16.dp),
            horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(16.dp)) {
            Column(Modifier.widthIn(max = 760.dp).fillMaxWidth()) {
                Text("NetGo 远程桌面", style = MaterialTheme.typography.headlineMedium)
                Text("连接你的电脑，随时开始远程协助", style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            RemoteCard("连接远程设备", "独立直连 · 无需站点账号", Modifier.widthIn(max = 760.dp)) { DirectPanel(model) }
            if (message.isNotEmpty()) Text(message, Modifier.widthIn(max = 760.dp).fillMaxWidth(),
                style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            siteContent()
            RemoteCard("已下载文件", modifier = Modifier.widthIn(max = 760.dp)) {
                RemoteDownloadsView(remember { RemoteDownloads.shared(context) }, picker)
            }
        }
    }
}
