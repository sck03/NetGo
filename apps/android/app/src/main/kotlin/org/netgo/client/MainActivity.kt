package org.netgo.client

import android.app.Activity
import android.content.Intent
import android.net.VpnService
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.lifecycle.ViewModelProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import kotlinx.coroutines.launch
import org.json.JSONObject
import org.netgo.client.ui.theme.NetGoTheme

class MainActivity : ComponentActivity(), DocumentPicker {
    private val model by lazy { ViewModelProvider(this)[ClientViewModel::class.java] }
    private val permission = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        val request = model.pending; model.pending = null
        if (it.resultCode == Activity.RESULT_OK && request != null) startConnection(request)
        else NetGoRuntime.message.value = "VPN 授权已取消"
    }
    private fun startConnection(value: ConnectionRequest) {
        ContextCompat.startForegroundService(this, Intent(this, NetGoVpnService::class.java).setAction("connect")
            .putExtra("site", value.site).putExtra("alias", value.alias).putExtra("password", value.password).putExtra("internet", value.internet).putExtra("replace", value.replace))
    }
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent { NetGoTheme { Screen(model, this@MainActivity) { site, alias, password, internet, replace ->
            val request = ConnectionRequest(site, alias, password, internet, replace); val approval = VpnService.prepare(this)
            if (approval == null) startConnection(request) else { model.pending = request; permission.launch(approval) }
        } } }
    }
    override var documentPickerActive: Boolean
        get() = model.documentPickerActive
        set(value) { model.documentPickerActive = value }
    override fun openDocument(launch: () -> Unit) {
        documentPickerActive = true
        NativeRemote.releaseCurrentInput()
        try { launch() } catch (e: Exception) { documentPickerActive = false; throw e }
    }
    override fun onStart() {
        super.onStart()
        NetGoRuntime.setVisible(true)
        if (model.siteRequested) startService(Intent(this, NetGoVpnService::class.java))
    }
    override fun onStop() {
        NetGoRuntime.setVisible(false)
        NativeRemote.releaseCurrentInput()
        if (!isChangingConfigurations && !documentPickerActive) model.closeRemote()
        super.onStop()
    }
}

@Composable private fun Screen(model: ClientViewModel, picker: DocumentPicker, connect: (String, String, String, Boolean, Boolean) -> Unit) {
    val context = androidx.compose.ui.platform.LocalContext.current
    val message by NetGoRuntime.message.collectAsState()
    Surface(Modifier.fillMaxSize()) {
        Column(Modifier.safeDrawingPadding().padding(16.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text("NetGo", style = MaterialTheme.typography.headlineMedium)
            DirectPanel(model)
            if (message.isNotEmpty()) Text(message)
            model.remote?.let { session ->
                key(session) { RemoteScreen(session, picker) { model.closeRemote() } }
            }
            HorizontalDivider()
            if (model.siteRequested) {
                SitePanel(model, connect)
            } else {
                OutlinedButton(onClick = {
                    model.siteRequested = true
                    context.startService(Intent(context, NetGoVpnService::class.java))
                }) { Text("打开站点网络和远程桌面") }
            }
            RemoteDownloadsView(remember { RemoteDownloads.shared(context) }, picker)
        }
    }
}

@Composable private fun SitePanel(model: ClientViewModel, connect: (String, String, String, Boolean, Boolean) -> Unit) {
    val profiles by NetGoRuntime.profiles.collectAsState()
    val inventory by NetGoRuntime.inventory.collectAsState()
    val status by NetGoRuntime.status.collectAsState()
    var site by rememberSaveable { mutableStateOf(NetGoRuntime.selectedSite) }; var alias by rememberSaveable { mutableStateOf("") }; var password by remember { mutableStateOf("") }
    var select by remember { mutableStateOf(false) }; val target = model.remote?.host ?: ""
    var internet by rememberSaveable { mutableStateOf(false) }; var replace by rememberSaveable { mutableStateOf(false) }
    var viewOnly by rememberSaveable { mutableStateOf(false) }; var audio by rememberSaveable { mutableStateOf(true) }
    var pendingImport by remember { mutableStateOf<String?>(null) }
    val context = androidx.compose.ui.platform.LocalContext.current
    LaunchedEffect(profiles) { if (site.isEmpty() && profiles.isNotEmpty()) { site = profiles.first().first; NetGoRuntime.selectedSite = site } }
    val importer = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) NetGoRuntime.scope.launch {
            try {
                val text = context.contentResolver.openInputStream(uri)!!.use { stream ->
                    val output = java.io.ByteArrayOutputStream(); val buffer = ByteArray(4096)
                    while (true) { val count = stream.read(buffer); if (count < 0) break; require(output.size() + count <= 65536); output.write(buffer, 0, count) }
                    output.toByteArray().toString(Charsets.UTF_8)
                }
                val next = JSONObject(text); val previous = org.json.JSONArray(NetGoRuntime.ready().profiles())
                val old = (0 until previous.length()).map { previous.getJSONObject(it) }.firstOrNull { it.getString("ID") == next.getString("ID") }
                if (old != null && (old.optString("Origin") != next.optString("Origin") || old.optString("CA") != next.optString("CA"))) pendingImport = text else NetGoRuntime.importProfile(text)
            } catch (_: Exception) { NetGoRuntime.message.value = "无法读取有效站点配置" }
        }
    }
    if (pendingImport != null) AlertDialog(onDismissRequest = { pendingImport = null }, title = { Text("确认新的站点身份") }, text = { Text("文件更改了站点地址或证书。请确认它来自你的服务器管理员后继续。") }, confirmButton = { TextButton(onClick = { pendingImport?.let { NetGoRuntime.importProfile(it, true) }; pendingImport = null }) { Text("确认导入") } }, dismissButton = { TextButton(onClick = { pendingImport = null }) { Text("取消") } })
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text("站点网络", style = MaterialTheme.typography.titleMedium)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Box { OutlinedButton(onClick = { select = true }) { Text(profiles.firstOrNull { it.first == site }?.second ?: "选择站点") }
                DropdownMenu(select, onDismissRequest = { select = false }) { profiles.forEach { item -> DropdownMenuItem(text = { Text(item.second) }, onClick = { model.closeSiteRemote(); site = item.first; NetGoRuntime.selectedSite = site; select = false }) } }
            }; OutlinedButton(onClick = { importer.launch(arrayOf("application/json", "text/plain")) }) { Text("导入站点") }
        }
        OutlinedTextField(alias, onValueChange = { alias = it }, label = { Text("账号") }, singleLine = true, modifier = Modifier.fillMaxWidth())
        OutlinedTextField(password, onValueChange = { password = it }, label = { Text("密码") }, visualTransformation = PasswordVisualTransformation(), singleLine = true, modifier = Modifier.fillMaxWidth())
        Row { Checkbox(checked = replace, onCheckedChange = { replace = it }); Text("替换此账号的其他连接") }
        Row { Checkbox(checked = internet, onCheckedChange = { internet = it }); Text("通过旁路由访问互联网（需要账号授权）") }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Button(onClick = { connect(site, alias, password, internet, replace); password = "" }, enabled = site.isNotEmpty() && alias.isNotEmpty() && password.isNotEmpty()) { Text("连接网络") }
            OutlinedButton(onClick = { model.closeSiteRemote(); NetGoRuntime.disconnect() }) { Text("断开") }
        }
        Text(status.optString("state", "disconnected") + "  " + status.optString("error"))
        if (status.optString("state") == "connected") status.optJSONObject("data")?.let { data ->
            val candidate = status.optString("control_candidate")
            if (candidate.isNotEmpty()) Text("控制入口 $candidate")
            val path = when (data.optString("path")) {
                "direct" -> "直连"
                "local_relay" -> "本地中继"
                "auxiliary_relay" -> "VPS 中继"
                "relay_unknown" -> "中继（待识别）"
                else -> "等待连接"
            }
            Text("$path · 接收 / 发送（KiB）\n网关 ${data.optLong("rx") / 1024} / ${data.optLong("tx") / 1024} · 全部节点 ${data.optLong("total_rx") / 1024} / ${data.optLong("total_tx") / 1024}")
        }
        HorizontalDivider()
        Text("站点远程桌面", style = MaterialTheme.typography.titleMedium)
        OutlinedButton(onClick = { NetGoRuntime.selectedSite = site; NetGoRuntime.refreshHosts() }, enabled = status.optBoolean("remote_ready") && !inventory.loading) { Text("更新远程主机") }
        Row { Checkbox(checked = viewOnly, onCheckedChange = { viewOnly = it }, enabled = target.isEmpty()); Text("仅观看") }
        Row { Checkbox(checked = audio, onCheckedChange = { audio = it }, enabled = target.isEmpty()); Text("播放对方声音（主机支持时）") }
        inventory.hosts.forEach { host -> OutlinedButton(enabled = target.isEmpty() && host.ready && status.optBoolean("remote_ready"), onClick = { model.openRemote(context, site, host.id, viewOnly, audio) }) { Text(host.label) } }
        if (inventory.loading) Text("正在加载主机…")
        if (inventory.hasMore) OutlinedButton(onClick = { NetGoRuntime.loadMoreHosts() }, enabled = !inventory.loading && status.optBoolean("remote_ready")) { Text("加载更多主机") }
        LaunchedEffect(site, status.optBoolean("remote_active")) { if (!status.optBoolean("remote_active")) model.closeSiteRemote() }
        status.optJSONObject("lease")?.optJSONArray("resources")?.let { values ->
            if (values.length() > 0) Text("已授权资源")
            for (index in 0 until values.length()) { val resource = values.getJSONObject(index); Text(resource.optString("name") + " · " + resource.optString("cidr")) }
        }
    }
}
