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
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.res.painterResource

internal fun JSONObject.peerHealth(): List<PeerHealth> {
    val list = optJSONArray("peers") ?: return emptyList()
    return (0 until list.length()).mapNotNull { index ->
        runCatching { PeerHealth.parse(list.getJSONObject(index)) }.getOrNull()
    }
}

internal fun PeerHealth.pathLabel(): String {
    val kind = when {
        path == "gateway" -> "经站点网关"
        !reachable -> "等待握手"
        path == "relay" -> "中继"
        path == "direct" -> "直连"
        else -> "路径未知"
    }
    return if (path != "gateway" && reachable && latencyMs != null) "$kind · $latencyMs ms" else kind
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

@Composable internal fun SiteDevices(model: SiteViewModel, openNetwork: () -> Unit, onConnect: (DirectRequest, ByteArray) -> Unit) {
    val status by NetGoRuntime.status.collectAsState()
    val site = status.optString("site_id")
    val access = status.directoryAccess()
    if (!status.remoteReadyFor(site) || access == null) {
        ClientPage {
            InvitationCard(model, onConnect)
            val state = status.optString("state", "disconnected")
            RemoteCard("站点设备", siteStatus(state, status.optString("error"))) {
                Text(if (status.remoteActiveFor(site)) "正在恢复网关连接，已有会话可继续等待，暂不能新建会话。"
                    else "连接站点后，可以查找已授权的电脑。")
                OutlinedButton(onClick = openNetwork) { Text("打开网络") }
            }
        }
        return
    }
    val directory = NetGoRuntime.directory
    val inventory by directory.inventory.collectAsState()
    val peers = remember(status) { status.optJSONObject("data")?.peerHealth().orEmpty().associateBy { it.id } }
    val favorites = rememberFavorites(access.account)
    val recent = model.history(access.account)
    val visible by NetGoRuntime.visible.collectAsState()
    var filter by rememberSaveable(access) { mutableStateOf(DeviceFilter.ALL) }
    val selected = model.selected(access)
    fun select(host: RemoteHost?) = model.select(access, host)
    var readyOnly by rememberSaveable(access) { mutableStateOf(false) }
    val hosts = remember(inventory.hosts, readyOnly, filter, favorites.ids, recent) {
        filter.rows(inventory.hosts, readyOnly, favorites.ids.orEmpty(), recent)
    }
    val idle = !inventory.loading && inventory.error.isEmpty() && model.pendingDirect == null
    val readyCount = remember(inventory.hosts) { inventory.hosts.count { it.ready } }
    val current = remember(hosts, selected) { hosts.firstOrNull { it.id == selected?.id } }
    DisposableEffect(access, visible) {
        if (visible) directory.load() else directory.pause()
        onDispose { directory.pause() }
    }
    BoxWithConstraints(Modifier.widthIn(max = 1120.dp).fillMaxSize()) {
        val wide = maxWidth >= 800.dp
        Row(Modifier.fillMaxSize(), horizontalArrangement = Arrangement.spacedBy(16.dp)) {
            LazyColumn(Modifier.weight(1f).fillMaxHeight(), verticalArrangement = Arrangement.spacedBy(8.dp),
                contentPadding = PaddingValues(bottom = 16.dp)) {
                item("direct") { InvitationCard(model, onConnect) }
                item("filters") {
                    RemoteCard("我的设备", "已加载 ${inventory.hosts.size} 台 · $readyCount 台可连接") {
                        OutlinedTextField(inventory.search, { select(null); directory.load(search = it) },
                            label = { Text("搜索名称、系统或编号") }, singleLine = true,
                            modifier = Modifier.fillMaxWidth(), isError = inventory.error.isNotEmpty(),
                            trailingIcon = if (inventory.search.isEmpty()) null else ({
                                TextButton(onClick = { select(null); directory.load(search = "") }) { Text("清除") }
                            }))
                        SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                            DeviceFilter.entries.forEachIndexed { index, choice ->
                                SegmentedButton(
                                    selected = filter == choice,
                                    onClick = { select(null); filter = choice },
                                    shape = SegmentedButtonDefaults.itemShape(index, DeviceFilter.entries.size)
                                ) { Text(choice.label) }
                            }
                        }
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            FilterChip(readyOnly, { select(null); readyOnly = !readyOnly }, label = { Text("只看可连接") })
                            Spacer(Modifier.weight(1f))
                            TextButton(enabled = !inventory.loading, onClick = { directory.load() }) { Text("刷新") }
                        }
                        if (inventory.loading) LinearProgressIndicator(Modifier.fillMaxWidth())
                        if (inventory.error.isNotEmpty()) Text(inventory.error, color = MaterialTheme.colorScheme.error)
                    }
                }
                if (hosts.isEmpty() && !inventory.loading && inventory.error.isEmpty()) item("empty") {
                    Text(when {
                        inventory.hasMore -> "当前页没有匹配的设备，可继续加载。"
                        inventory.search.isNotEmpty() || readyOnly || filter != DeviceFilter.ALL -> "没有匹配的设备，请调整搜索词或筛选条件。"
                        else -> "暂无已授权设备，可联系管理员添加桌面授权。"
                    })
                }
                items(hosts, key = { "host:" + it.id }) { host ->
                    val chosen = current?.id == host.id || (wide && current == null && host == hosts.first())
                    OutlinedCard(onClick = { select(if (!wide && chosen) null else host) },
                        colors = CardDefaults.outlinedCardColors(containerColor = if (chosen)
                            MaterialTheme.colorScheme.secondaryContainer else MaterialTheme.colorScheme.surface)) {
                        Row(Modifier.fillMaxWidth().padding(16.dp), verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                            Icon(painterResource(R.drawable.ic_devices), null, tint = MaterialTheme.colorScheme.primary)
                            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                Text(host.name, style = MaterialTheme.typography.titleMedium,
                                    maxLines = 1, overflow = TextOverflow.Ellipsis)
                                Text(listOf(host.platform, host.availability).filter { it.isNotBlank() }.joinToString(" · "),
                                    style = MaterialTheme.typography.bodyMedium,
                                    color = if (host.ready) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                            TextButton(onClick = { favorites.toggle(host.id) }, enabled = favorites.ids != null) {
                                Text(if (host.id in favorites.ids.orEmpty()) "取消收藏" else "收藏")
                            }
                        }
                    }
                    if (chosen && !wide) HostDetails(host, peers[host.id], model, access, idle)
                }
                if (inventory.hasMore) item("more") {
                    OutlinedButton(onClick = { directory.load(more = true) }, enabled = !inventory.loading) { Text("加载更多") }
                }
            }
            if (wide) Column(Modifier.weight(1f).fillMaxHeight().verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(16.dp)) {
                (current ?: hosts.firstOrNull())?.let { host ->
                    HostDetails(host, peers[host.id], model, access, idle)
                }
                if (hosts.isEmpty()) RemoteCard("设备详情", "选择设备后查看连接方式与授权") {
                    Text("可使用左侧邀请直接连接，或调整设备筛选条件。")
                }
            }
        }
    }
}

@Composable private fun HostDetails(host: RemoteHost, peer: PeerHealth?, model: SiteViewModel, access: DirectoryAccess, idle: Boolean) {
    val context = LocalContext.current
    RemoteCard(host.name, host.details) {
        val requested = model.permissions(access, host)
        Button(enabled = host.ready && idle, modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
            onClick = { model.connectHost(context, access, host, requested) }) { Text("连接此电脑") }
        if (host.ready) {
            ViewerPermissions(requested, idle, host.capabilities) { model.select(access, host, it) }
        }
        var details by remember(host.id) { mutableStateOf(false) }
        TextButton(onClick = { details = !details }) { Text(if (details) "收起设备详情" else "设备与连接详情") }
        if (details) {
            HorizontalDivider()
            Text("设备 ID  ${host.id}", style = MaterialTheme.typography.bodyMedium)
            Text("最后在线  ${host.lastSeenLabel}", style = MaterialTheme.typography.bodyMedium)
            Text("桌面授权 · ${host.expiryLabel}", style = MaterialTheme.typography.bodyMedium)
            Text(peer?.let { it.ip + " · " + it.pathLabel() } ?: "建立连接后可查看传输路径",
                style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}
