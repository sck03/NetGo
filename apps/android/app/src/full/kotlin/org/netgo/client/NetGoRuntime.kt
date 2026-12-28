package org.netgo.client

import kotlinx.coroutines.*
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.json.JSONArray
import org.json.JSONObject
import org.netgo.runtime.Client
import java.util.concurrent.atomic.AtomicLong

object NetGoRuntime {
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    @Volatile var client: Client? = null
        private set
    val message = viewerMessage
    val profiles = MutableStateFlow<List<Pair<String, String>>>(emptyList())
    val inventory = MutableStateFlow(RemoteHostInventory())
    @Synchronized private fun clearHosts() { inventory.value = RemoteHostInventory() }
    val status = MutableStateFlow(JSONObject().put("state", "disconnected"))
    private val connections = Mutex()
    private val epoch = AtomicLong()
    @Volatile var selectedSite = ""
        set(value) { if (field != value) { field=value; disconnect() } }
    private var polling: Job? = null
    val running = MutableStateFlow(false)
    private val visible = MutableStateFlow(false)
    private val starting = AtomicLong()
    fun setVisible(value: Boolean) { visible.value = value }
    suspend fun ready(): Client = withTimeoutOrNull(15000) {
        var value = client
        while (value == null) { delay(50); value = client }
        value
    } ?: error("客户端初始化超时，请重试连接")
    fun execute(action: suspend (Client) -> Unit): Job {
        val version = epoch.get()
        return scope.launch {
            try { val value = ready(); if (version == epoch.get()) action(value) }
            catch (error: CancellationException) { throw error }
            catch (error: Exception) { if (version == epoch.get()) message.value = error.message ?: "操作失败" }
        }
    }
    @Synchronized fun attach(value: Client) {
        if (client !== value) clearHosts()
        client = value; polling?.cancel()
        polling = scope.launch {
            var profilesRevision = -1L
            var lastWire: String? = null
            var lastSnapshot: JSONObject? = null
            while (isActive && client === value) {
                combine(visible, running) { shown, active -> shown || active }.first { it }
                val version=epoch.get()
                try {
                    val wire = value.status()
                    val next = if (wire == lastWire && lastSnapshot != null) lastSnapshot else JSONObject(wire)
                    if (client === value && version == epoch.get()) {
                        val wasActive = status.value.remoteActiveFor(selectedSite)
                        lastWire = wire
                        lastSnapshot = next
                        status.value = next
                        val state = next.optString("state")
                        if (starting.get() == 0L && (state == "disconnected" || state == "failed")) running.value = false
                        if (wasActive && !next.remoteActiveFor(selectedSite)) { clearHosts(); NativeRemote.stopSiteSession() }
                        val revision = next.optLong("profiles_revision")
                        if (profilesRevision != revision) {
                            refreshProfiles(value)
                            profilesRevision = revision
                        }
                    }
                } catch (error: CancellationException) { throw error }
                catch (error: Exception) {
                    if (client === value && version == epoch.get()) {
                        status.value = JSONObject(status.value.toString()).put("remote_ready", false)
                        message.value = "暂时无法读取连接状态"
                    }
                }
                delay(2000)
            }
        }
        message.value = "导入站点后使用已有账号连接"
    }
    fun refreshProfiles(value: Client) {
        val data = JSONArray(value.profiles())
        if (client !== value) return
        profiles.value = (0 until data.length()).map { data.getJSONObject(it).let { p -> p.getString("ID") to p.getString("Name") } }
        if (selectedSite.isEmpty() && profiles.value.isNotEmpty()) selectedSite = profiles.value.first().first
    }
    // Only the controller decides whether an import needs explicit approval.
    suspend fun importProfile(text: String, approved: Boolean): Boolean = withContext(Dispatchers.IO) {
        val value = ready()
        try {
            if (approved) value.importProfileTrusted(text) else value.importProfile(text)
        } catch (error: Exception) {
            if (!approved && error.message == "site_trust_changed") return@withContext false
            throw error
        }
        refreshProfiles(value)
        message.value = "站点已导入"
        true
    }
    fun connect(site: String, alias: String, password: String, internet: Boolean, replace: Boolean) {
        selectedSite = site
        val version = epoch.incrementAndGet()
        starting.set(version); running.value = true; clearHosts(); NativeRemote.stopSiteSession()
        status.value = JSONObject().put("state", "probing").put("site_id", site)
        scope.launch {
            try {
                val value = ready()
                connections.withLock {
                    if (version != epoch.get() || client !== value) return@withLock
                    value.connectMode(site, alias, password, replace, internet)
                    if (version != epoch.get()) value.disconnect()
                }
            } catch (error: CancellationException) { throw error }
            catch (error: Exception) {
                if (version == epoch.get()) {
                    running.value = false
                    status.value = JSONObject().put("state", "failed").put("site_id", site).put("error", error.message)
                    message.value = siteStatus("failed", error.message)
                }
            } finally { starting.compareAndSet(version, 0) }
        }
    }
    fun disconnect() {
        val version=epoch.incrementAndGet(); clearHosts(); NativeRemote.stopSiteSession()
        status.value = JSONObject().put("state", "disconnected")
        // Cancellation must never wait for initialization or an ordinary UI job.
        starting.set(0); running.value = false
        val value = client ?: return
        value.cancel()
        scope.launch { connections.withLock { if (version == epoch.get() && client === value) runCatching { value.disconnect() } } }
    }
    fun refreshHosts() = loadHosts(false)
    fun loadMoreHosts() = loadHosts(true)
    @Synchronized private fun loadHosts(more: Boolean) {
        if (!status.value.remoteReadyFor(selectedSite)) return
        val client = this.client ?: return
        val loading = inventory.value.begin(more) ?: return
        val query = checkNotNull(loading.pending)
        val site = selectedSite
        val version = epoch.get()
        inventory.value = loading
        scope.launch {
            try {
                if (version != epoch.get() || inventory.value.pending !== query) return@launch
                val path = "/netgo/v3/remote" + if (query.after.isEmpty()) "" else "?after=${query.after}"
                val page = RemoteHostPage.parse(client.remoteCall(site, "GET", path, "", "", null), query.after)
                synchronized(NetGoRuntime) {
                    if (version != epoch.get() || NetGoRuntime.client !== client || inventory.value.pending !== query ||
                        site != selectedSite || !status.value.remoteActiveFor(site)) return@synchronized
                    val updated = inventory.value.finish(query, page)
                    inventory.value = updated
                    if (updated.hosts.isEmpty()) message.value = if (updated.hasMore) "本页暂无可观看主机，可继续加载" else "暂无已授权主机"
                }
            } catch (error: CancellationException) { throw error }
            catch (error: Exception) {
                synchronized(NetGoRuntime) {
                    if (version == epoch.get() && inventory.value.pending === query) {
                        message.value = error.message?.let(::remoteAccessMessage) ?: "读取主机列表失败"
                    }
                }
            }
        }.invokeOnCompletion {
            synchronized(NetGoRuntime) { inventory.value = inventory.value.finish(query) }
        }
    }
    @Synchronized fun detach(value: Client) {
        value.cancel()
        if (client === value) {
            epoch.incrementAndGet(); starting.set(0); running.value=false; clearHosts(); NativeRemote.stopSiteSession(); polling?.cancel(); polling=null; client=null
            status.value=JSONObject().put("state", "disconnected")
        }
        scope.launch { runCatching { value.close() } }
    }
}
