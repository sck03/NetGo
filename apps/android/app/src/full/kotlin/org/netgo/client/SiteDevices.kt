package org.netgo.client

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import org.json.JSONObject

internal fun JSONObject.peerHealth(): List<PeerHealth> {
    val list = optJSONArray("peers") ?: return emptyList()
    return (0 until list.length()).mapNotNull { index ->
        runCatching { PeerHealth.parse(list.getJSONObject(index)) }.getOrNull()
    }
}

internal fun PeerHealth.pathLabel(): String {
    val kind = when {
        !reachable -> "等待握手"
        path == "relay" -> "中继"
        path == "direct" -> "直连"
        else -> "路径未知"
    }
    return if (reachable && latencyMs != null) "$kind · $latencyMs ms" else kind
}

@Composable internal fun PeerList(peers: List<PeerHealth>) {
    LazyColumn(Modifier.fillMaxWidth().heightIn(max = 280.dp)) {
        items(peers, key = { it.id }) { peer ->
            ListItem(supportingContent = { Text(peer.pathLabel()) }) {
                Text((if (peer.gateway) "网关 · " else "") + peer.ip)
            }
        }
    }
}

@Composable internal fun SiteDevices(model: SiteViewModel, openNetwork: () -> Unit) {
    val status by NetGoRuntime.status.collectAsState()
    val site = status.optString("site_id")
    if (!status.remoteReadyFor(site)) {
        ClientPage {
            InvitationCard(model)
            val state = status.optString("state", "disconnected")
            RemoteCard("站点设备", siteStatus(state, status.optString("error"))) {
                Text("连接站点后，在这里查看可访问的电脑。")
                OutlinedButton(onClick = openNetwork) { Text("打开网络") }
            }
        }
        return
    }
    val inventory by NetGoRuntime.inventory.collectAsState()
    val peers = remember(status) { status.optJSONObject("data")?.peerHealth().orEmpty().associateBy { it.id } }
    var selected by rememberSaveable(site) { mutableStateOf<String?>(null) }
    var search by rememberSaveable(site) { mutableStateOf("") }
    var readyOnly by rememberSaveable(site) { mutableStateOf(false) }
    val hosts = remember(inventory.hosts, search, readyOnly) {
        val query = search.trim()
        inventory.hosts.filter { (!readyOnly || it.ready) &&
            (it.name.contains(query, ignoreCase = true) || it.id.contains(query, ignoreCase = true)) }
            .sortedByDescending { it.ready }
    }
    val current = remember(hosts, selected) { hosts.firstOrNull { it.id == selected } }
    LaunchedEffect(site) { if (inventory.hosts.isEmpty() && !inventory.loading) NetGoRuntime.refreshHosts() }
    BoxWithConstraints(Modifier.widthIn(max = 1120.dp).fillMaxSize()) {
        val wide = maxWidth >= 800.dp
        Row(Modifier.fillMaxSize(), horizontalArrangement = Arrangement.spacedBy(16.dp)) {
            LazyColumn(Modifier.weight(1f).fillMaxHeight(), verticalArrangement = Arrangement.spacedBy(8.dp),
                contentPadding = PaddingValues(bottom = 16.dp)) {
                item("filters") {
                    RemoteCard("站点设备", "已加载 ${inventory.hosts.size} 台 · 仅显示有观看权限的电脑") {
                        OutlinedTextField(search, { search = it }, label = { Text("搜索已加载设备的名称或编号") },
                            singleLine = true, modifier = Modifier.fillMaxWidth())
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            FilterChip(readyOnly, { readyOnly = !readyOnly }, label = { Text("只看可连接") })
                            Spacer(Modifier.weight(1f))
                            TextButton(enabled = !inventory.loading, onClick = { NetGoRuntime.refreshHosts() }) { Text("刷新") }
                        }
                    }
                }
                if (hosts.isEmpty() && !inventory.loading) item("empty") { Text("当前没有匹配的设备，可刷新或调整筛选条件。") }
                items(hosts, key = { "host:" + it.id }) { host ->
                    val chosen = current?.id == host.id
                    OutlinedCard(onClick = { selected = if (chosen) null else host.id },
                        colors = CardDefaults.outlinedCardColors(containerColor = if (chosen)
                            MaterialTheme.colorScheme.secondaryContainer else MaterialTheme.colorScheme.surface)) {
                        Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            Text(host.name, style = MaterialTheme.typography.titleMedium)
                            Text(host.availability, color = if (host.ready) MaterialTheme.colorScheme.primary
                                else MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                    if (chosen && !wide) HostDetails(host, peers[host.id], model, site, !inventory.loading)
                }
                if (inventory.loading) item("progress") { LinearProgressIndicator(Modifier.fillMaxWidth()) }
                if (inventory.hasMore) item("more") {
                    OutlinedButton(onClick = { NetGoRuntime.loadMoreHosts() }, enabled = !inventory.loading) { Text("加载更多") }
                }
                if (!wide) item("direct") { InvitationCard(model) }
            }
            if (wide) Column(Modifier.weight(1f).fillMaxHeight().verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(16.dp)) {
                if (current != null) HostDetails(current, peers[current.id], model, site, !inventory.loading)
                else Text("选择一台设备查看权限和连接详情。")
                InvitationCard(model)
            }
        }
    }
}

@Composable private fun HostDetails(host: RemoteHost, peer: PeerHealth?, model: SiteViewModel, site: String, idle: Boolean) {
    val context = LocalContext.current
    RemoteCard(host.name, host.label) {
        if (peer != null) Text(peer.ip + " · " + peer.pathLabel())
        if (host.ready) {
            var requested by remember(host.id, host.capabilities) { mutableIntStateOf(ClientContract.view) }
            ViewerPermissions(requested, idle, host.capabilities) { requested = it }
            Button(enabled = idle, onClick = { model.connectHost(context, site, host, requested) }) { Text("连接此电脑") }
        }
    }
}
