package org.netgo.client

import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp

@Composable internal fun SitePanel(model: SiteViewModel, connect: (String, String, String, Boolean, Boolean) -> Unit) {
    val profiles by NetGoRuntime.profiles.collectAsState()
    val inventory by NetGoRuntime.inventory.collectAsState()
    val status by NetGoRuntime.status.collectAsState()
    var site by rememberSaveable { mutableStateOf(NetGoRuntime.selectedSite) }
    var alias by rememberSaveable(site) { mutableStateOf("") }; var password by remember(site) { mutableStateOf("") }
    var select by remember { mutableStateOf(false) }
    var internet by rememberSaveable(site) { mutableStateOf(false) }; var replace by rememberSaveable(site) { mutableStateOf(false) }
    val remoteReady = status.remoteReadyFor(site)
    var selected by remember(site) { mutableStateOf<String?>(null) }
    val context = androidx.compose.ui.platform.LocalContext.current
    LaunchedEffect(profiles) { if (site.isEmpty() && profiles.isNotEmpty()) { site = profiles.first().first; NetGoRuntime.selectedSite = site } }
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Box { OutlinedButton(onClick = { select = true }) { Text(profiles.firstOrNull { it.first == site }?.second ?: "选择站点") }
                DropdownMenu(select, onDismissRequest = { select = false }) { profiles.forEach { item -> DropdownMenuItem(text = { Text(item.second) }, onClick = {
                    model.pending = null; model.closeSiteRemote()
                    site = item.first; NetGoRuntime.selectedSite = site; select = false
                }) } }
            }
            SiteImportButton()
        }
        OutlinedTextField(alias, onValueChange = { alias = it }, label = { Text("账号") }, singleLine = true, modifier = Modifier.fillMaxWidth())
        OutlinedTextField(password, onValueChange = { password = it }, label = { Text("密码") }, visualTransformation = PasswordVisualTransformation(), singleLine = true, modifier = Modifier.fillMaxWidth())
        Row(verticalAlignment = androidx.compose.ui.Alignment.CenterVertically) { Checkbox(checked = replace, onCheckedChange = { replace = it }); Text("替换此账号的其他连接") }
        Row(verticalAlignment = androidx.compose.ui.Alignment.CenterVertically) { Checkbox(checked = internet, onCheckedChange = { internet = it }); Text("通过旁路由访问互联网（需要账号授权）") }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Button(onClick = { connect(site, alias, password, internet, replace); password = "" }, enabled = model.pending == null && !remoteReady && site.isNotEmpty() && alias.isNotEmpty() && password.isNotEmpty()) { Text("连接网络") }
            OutlinedButton(onClick = { model.pending = null; model.closeSiteRemote(); NetGoRuntime.disconnect() }) { Text("断开") }
        }
        Text(siteStatus(status.optString("state", "disconnected"), status.optString("error")))
        if (status.optString("state") == "connected") status.optJSONObject("data")?.let { data ->
            val candidate = status.optString("control_candidate")
            if (candidate.isNotEmpty()) Text("控制入口 $candidate")
            val path = when (data.optString("path")) {
                "direct" -> "直连"
                "relay" -> "中继"
                else -> "等待连接"
            }
            Text("$path · 接收 / 发送（KiB）\n本周期 ${data.optLong("rx") / 1024} / ${data.optLong("tx") / 1024} · 累计 ${data.optLong("total_rx") / 1024} / ${data.optLong("total_tx") / 1024}")
        }
        HorizontalDivider()
        Text("站点远程桌面", style = MaterialTheme.typography.titleMedium)
        OutlinedButton(onClick = { NetGoRuntime.refreshHosts() }, enabled = remoteReady && !inventory.loading) { Text("更新远程主机") }
        inventory.hosts.forEach { host ->
            key(host.id) {
                val enabled = host.ready && remoteReady && !inventory.loading
                OutlinedButton(enabled = enabled, onClick = {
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
        if (inventory.loading) Text("正在加载主机…")
        if (inventory.hasMore) OutlinedButton(onClick = { NetGoRuntime.loadMoreHosts() }, enabled = !inventory.loading && remoteReady) { Text("加载更多主机") }
        status.optJSONObject("lease")?.optJSONArray("resources")?.let { values ->
            if (values.length() > 0) Text("已授权资源")
            for (index in 0 until values.length()) { val resource = values.getJSONObject(index); Text(resource.optString("name") + " · " + resource.optString("cidr")) }
        }
    }
}
