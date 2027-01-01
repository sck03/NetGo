package org.netgo.client

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import androidx.compose.ui.unit.dp
import androidx.compose.ui.Alignment
import org.json.JSONObject

private val panelWidth = Modifier.widthIn(max = 760.dp)

@Composable internal fun SitePanel(model: SiteViewModel, connect: (ConnectionRequest) -> Unit) {
    val profiles by NetGoRuntime.profiles.collectAsState()
    val status by NetGoRuntime.status.collectAsState()
    val online by NetGoRuntime.online.collectAsState()
    val running by NetGoRuntime.running.collectAsState()
    var site by remember { mutableStateOf(NetGoRuntime.selectedSite) }
    var select by remember { mutableStateOf(false) }
    val state = status.optString("state", "disconnected")
    val active = running || state !in listOf("disconnected", "failed")
    val error = status.optString("error")
    fun choose(id: String) {
        model.pending = null
        model.closeSiteRemote()
        site = id
        NetGoRuntime.selectedSite = id
        select = false
    }
    LaunchedEffect(profiles) {
        if (profiles.isNotEmpty() && profiles.none { it.id == site }) choose(profiles.first().id)
    }
    val selected = profiles.firstOrNull { it.id == site }
    RemoteCard(selected?.name ?: "添加站点",
        siteStatus(state, error), panelWidth) {
        if (online == false) Text("系统网络不可用，等待 Wi-Fi 或蜂窝网络恢复")
        if (active) {
            LinkSummary(status)
            OutlinedButton(onClick = {
                model.pending = null
                model.closeSiteRemote()
                NetGoRuntime.disconnect()
            }, enabled = state != "disconnecting") { Text("断开网络") }
        } else {
            if (profiles.size > 1) Box {
                OutlinedButton(onClick = { select = true }) { Text("切换站点") }
                DropdownMenu(select, onDismissRequest = { select = false }) {
                    profiles.forEach { item ->
                        DropdownMenuItem(text = { Text(item.name) }, onClick = { choose(item.id) })
                    }
                }
            }
            if (profiles.isEmpty()) Text("从管理员提供的 JSON 文件或文本开始，导入前请核对站点身份。")
            if (selected?.requiresImport == true) Text("站点配置不可用，请从管理员处获取新配置并重新导入。")
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) { SiteImportButton { id -> choose(id) } }
        }
    }
    if (!active && selected?.requiresImport == false) key(site) {
        SiteLogin(site, error == "session_conflict" && status.optString("site_id") == site, model.pending == null, connect)
    }
}

@Composable private fun SiteLogin(site: String, conflict: Boolean, idle: Boolean, submit: (ConnectionRequest) -> Unit) {
    var saveLogin by rememberSaveable { mutableStateOf(false) }
    var confirmForget by remember { mutableStateOf(false) }
    var alias by rememberSaveable { mutableStateOf("") }
    val password = remember { TextFieldState() }
    var internet by rememberSaveable { mutableStateOf(false) }
    var replace by remember(conflict, alias) { mutableStateOf(false) }
    RemoteCard("连接账号", modifier = panelWidth) {
        OutlinedTextField(alias, { alias = it }, label = { Text("账号") }, singleLine = true, modifier = Modifier.fillMaxWidth())
        OutlinedSecureTextField(state = password, label = { Text("密码") }, modifier = Modifier.fillMaxWidth())
        if (conflict) Row(verticalAlignment = Alignment.CenterVertically) {
            Checkbox(replace, { replace = it })
            Text("断开此账号的其他连接并重试")
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            Checkbox(internet, { internet = it })
            Text("通过旁路由访问互联网（需授权）")
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            Checkbox(saveLogin, { saveLogin = it })
            Text("在此设备加密保存登录信息")
        }
        Button(onClick = {
            submit(ConnectionRequest(site, alias.trim(), password.text.toString(), internet, conflict && replace, saveLogin))
            password.clearText()
        },
            enabled = idle && alias.isNotBlank() && password.text.isNotEmpty(), modifier = Modifier.fillMaxWidth()) { Text("连接网络") }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedButton(enabled = idle, onClick = { submit(ConnectionRequest(site, restore = true)) }) { Text("恢复登录") }
            TextButton(enabled = idle, onClick = { confirmForget = true }) { Text("忘记登录") }
        }
        if (confirmForget) AlertDialog(onDismissRequest = { confirmForget = false },
            title = { Text("忘记此站点的登录信息？") },
            text = { Text("站点和设备身份会保留，下次连接需重新输入账号和密码。") },
            confirmButton = { TextButton(onClick = { confirmForget = false; NetGoRuntime.forget(site) }) { Text("忘记") } },
            dismissButton = { TextButton(onClick = { confirmForget = false }) { Text("取消") } })
    }
}

@Composable private fun LinkSummary(status: JSONObject) {
    val vpnPresent by NetGoRuntime.vpnPresent.collectAsState()
    val data = status.optJSONObject("data")
    val peers = remember(data) { data?.peerHealth().orEmpty() }
    val gateway = peers.firstOrNull { it.gateway }
    val ready = status.remoteReadyFor(NetGoRuntime.selectedSite)
    val active = status.remoteActiveFor(NetGoRuntime.selectedSite)
    NetworkFact("系统 VPN", if (vpnPresent) "已检测到 NetGo 隧道" else "等待系统隧道")
    NetworkFact("站点网关", gateway?.pathLabel() ?: "等待网关")
    NetworkFact("站点远控", when {
        ready -> "可发起连接"
        active -> "仅保留已有会话"
        else -> "等待网络就绪"
    })
    if (data == null || status.optString("state") !in ClientContract.activeStates) return
    HorizontalDivider()
    data.optString("ip").takeIf { it.isNotBlank() }?.let {
        Text(it, style = MaterialTheme.typography.titleMedium, color = MaterialTheme.colorScheme.primary)
    }
    if (data.optBoolean("stats_stale")) Text("正在刷新网络统计")
    else Text("↓ " + formatBytes(data.optLong("rx")) + "/s    ↑ " + formatBytes(data.optLong("tx")) + "/s")
    Text("累计接收 " + formatBytes(data.optLong("total_rx")) + " · 发送 " + formatBytes(data.optLong("total_tx")),
        style = MaterialTheme.typography.bodySmall)
    if (peers.isNotEmpty()) {
        var showPeers by rememberSaveable { mutableStateOf(false) }
        TextButton(onClick = { showPeers = !showPeers }) {
            Text("对端路径 · ${peers.size}" + if (showPeers) " · 收起" else " · 展开")
        }
        if (showPeers) PeerList(peers)
    }
    val entry = status.optString("control_candidate")
    if (entry.isNotEmpty()) Text("控制入口 $entry", style = MaterialTheme.typography.bodySmall)
    val resources = status.optJSONObject("lease")?.optJSONArray("resources") ?: return
    var expanded by rememberSaveable { mutableStateOf(false) }
    TextButton(onClick = { expanded = !expanded }) { Text(if (expanded) "收起资源" else "已授权资源 · ${resources.length()}") }
    if (expanded) LazyColumn(Modifier.fillMaxWidth().heightIn(max = 320.dp)) {
        items(resources.length()) { index ->
            val item = resources.getJSONObject(index)
            ListItem(supportingContent = { Text(item.resourceTarget(status.optBoolean("internet"))) }) {
                Text(item.optString("name"))
            }
        }
    }
}

@Composable private fun NetworkFact(label: String, value: String) {
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(label, Modifier.weight(1f), color = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(value, Modifier.weight(2f), style = MaterialTheme.typography.titleSmall)
    }
}
