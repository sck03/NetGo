package org.netgo.client

import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.Alignment
import androidx.compose.ui.platform.LocalContext
import org.json.JSONObject

private val panelWidth = Modifier.widthIn(max = 760.dp)

@Composable internal fun SitePanel(model: SiteViewModel, connect: (String, String, String, Boolean, Boolean) -> Unit) {
    val profiles by NetGoRuntime.profiles.collectAsState()
    val status by NetGoRuntime.status.collectAsState()
    val running by NetGoRuntime.running.collectAsState()
    var site by rememberSaveable { mutableStateOf(NetGoRuntime.selectedSite) }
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
        if (profiles.isNotEmpty() && profiles.none { it.first == site }) choose(profiles.first().first)
    }
    RemoteCard(profiles.firstOrNull { it.first == site }?.second ?: "添加站点",
        siteStatus(state, error), panelWidth) {
        if (active) {
            if (state == "connected") LinkSummary(status)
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
                        DropdownMenuItem(text = { Text(item.second) }, onClick = { choose(item.first) })
                    }
                }
            }
            if (profiles.isEmpty()) Text("从管理员提供的 JSON 文件或文本开始，导入前请核对站点身份。")
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) { SiteImportButton { id -> choose(id) } }
        }
    }
    if (!active && site.isNotEmpty()) key(site) {
        SiteLogin(error == "session_conflict" && status.optString("site_id") == site, model.pending == null) {
            alias, password, internet, replace -> connect(site, alias, password, internet, replace)
        }
    }
    if (status.remoteReadyFor(site)) key(site) { SiteHosts(model, site) }
}

@Composable private fun SiteLogin(conflict: Boolean, idle: Boolean, submit: (String, String, Boolean, Boolean) -> Unit) {
    var alias by rememberSaveable { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var internet by rememberSaveable { mutableStateOf(false) }
    var replace by remember(conflict, alias) { mutableStateOf(false) }
    RemoteCard("连接账号", modifier = panelWidth) {
        OutlinedTextField(alias, { alias = it }, label = { Text("账号") }, singleLine = true, modifier = Modifier.fillMaxWidth())
        OutlinedTextField(password, { password = it }, label = { Text("密码") }, singleLine = true,
            visualTransformation = PasswordVisualTransformation(), modifier = Modifier.fillMaxWidth())
        if (conflict) Row(verticalAlignment = Alignment.CenterVertically) {
            Checkbox(replace, { replace = it })
            Text("断开此账号的其他连接并重试")
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            Checkbox(internet, { internet = it })
            Text("通过旁路由访问互联网（需授权）")
        }
        Button(onClick = { submit(alias.trim(), password, internet, conflict && replace); password = "" },
            enabled = idle && alias.isNotBlank() && password.isNotEmpty(), modifier = Modifier.fillMaxWidth()) { Text("连接网络") }
    }
}

@Composable private fun LinkSummary(status: JSONObject) {
    val data = status.optJSONObject("data") ?: return
    val path = when (status.optString("path")) {
        "direct" -> "直连"
        "relay" -> "中继"
        else -> "等待连接"
    }
    Text("${data.optString("ip")} · $path", style = MaterialTheme.typography.titleMedium, color = MaterialTheme.colorScheme.primary)
    Text("累计接收 ${data.optLong("total_rx") / 1024} KiB · 发送 ${data.optLong("total_tx") / 1024} KiB")
    val entry = status.optString("control_candidate")
    if (entry.isNotEmpty()) Text("控制入口 $entry", style = MaterialTheme.typography.bodySmall)
    val resources = status.optJSONObject("lease")?.optJSONArray("resources") ?: return
    var expanded by remember { mutableStateOf(false) }
    TextButton(onClick = { expanded = !expanded }) { Text(if (expanded) "收起资源" else "已授权资源 · ${resources.length()}") }
    if (expanded) for (index in 0 until resources.length()) {
        val item = resources.getJSONObject(index)
        val target = if (item.optString("protocol") == "internet") {
            if (status.optBoolean("internet")) "互联网出口已启用" else "互联网出口未启用"
        } else "${item.optString("cidr")} · ${item.optString("protocol").uppercase()}"
        Text("${item.optString("name")} · $target")
    }
}

@Composable private fun SiteHosts(model: SiteViewModel, site: String) {
    val inventory by NetGoRuntime.inventory.collectAsState()
    val context = LocalContext.current
    var selected by remember { mutableStateOf<String?>(null) }
    var search by rememberSaveable { mutableStateOf("") }
    var readyOnly by rememberSaveable { mutableStateOf(false) }
    val hosts = remember(inventory.hosts, search, readyOnly) {
        inventory.hosts.filter { (!readyOnly || it.ready) && it.name.contains(search.trim(), ignoreCase = true) }
            .sortedByDescending { it.ready }
    }
    LaunchedEffect(site) { if (inventory.hosts.isEmpty() && !inventory.loading) NetGoRuntime.refreshHosts() }
    RemoteCard("站点设备", "已加载 ${inventory.hosts.size} 台 · 仅列出有观看权限的主机", panelWidth) {
        OutlinedTextField(search, { search = it }, label = { Text("搜索已加载的设备") },
            singleLine = true, modifier = Modifier.fillMaxWidth())
        Row(verticalAlignment = Alignment.CenterVertically) {
            FilterChip(readyOnly, { readyOnly = !readyOnly }, label = { Text("只看可连接") })
            Spacer(Modifier.weight(1f))
            TextButton(enabled = !inventory.loading, onClick = { NetGoRuntime.refreshHosts() }) { Text("刷新") }
        }
        if (hosts.isEmpty() && !inventory.loading) Text("当前没有匹配的设备")
        hosts.forEach { host ->
            key(host.id) {
                val enabled = host.ready && !inventory.loading
                OutlinedButton(enabled = enabled, modifier = Modifier.fillMaxWidth(), onClick = {
                    selected = if (selected == host.id) null else host.id
                }) { Text(host.label) }
                if (selected == host.id && enabled) {
                    var requested by remember(host.capabilities) { mutableIntStateOf(VIEW) }
                    ViewerPermissions(requested, enabled, host.capabilities) { requested = it }
                    Button(onClick = {
                        model.connectHost(context, site, host, requested)
                        selected = null
                    }) { Text("连接此电脑") }
                }
            }
        }
        if (inventory.loading) LinearProgressIndicator(Modifier.fillMaxWidth())
        if (inventory.hasMore) OutlinedButton(onClick = { NetGoRuntime.loadMoreHosts() }, enabled = !inventory.loading) { Text("加载更多主机") }
    }
}
