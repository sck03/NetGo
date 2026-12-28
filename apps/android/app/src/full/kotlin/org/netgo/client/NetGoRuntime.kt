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
    val online = MutableStateFlow<Boolean?>(null)
    private var pending: ConnectionRequest? = null
    private var requestId = 0L

    @Synchronized internal fun stage(request: ConnectionRequest): Long {
        pending = request
        return ++requestId
    }

    @Synchronized internal fun takeRequest(id: Long): ConnectionRequest? {
        if (id != requestId) return null
        return pending.also { pending = null }
    }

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
                        val state = next.optString("state")
                        if ((starting.get() == 0L || state !in listOf("failed", "disconnected")) &&
                            !(state == "disconnected" && status.value.optString("state") == "failed")) status.value = next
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
                delay(if (visible.value || starting.get() != 0L) 2000 else 5000)
            }
        }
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
    fun forget(site: String) = execute { client ->
        connections.withLock {
            if (selectedSite == site && !running.value) {
                client.forget(site)
                message.value = "已忘记此站点的登录信息"
            }
        }
    }

    internal fun connect(request: ConnectionRequest) {
        val site = request.site
        selectedSite = site
        val version = epoch.incrementAndGet()
        starting.set(version); running.value = true; clearHosts(); NativeRemote.stopSiteSession()
        status.value = JSONObject().put("state", "probing").put("site_id", site)
        scope.launch {
            try {
                val value = ready()
                connections.withLock {
                    if (version != epoch.get() || client !== value) return@withLock
                    if (request.restore) value.restore(site)
                    else value.connect(site, request.alias, request.password, request.replace, request.internet, request.remember)
                    if (version == epoch.get()) {
                        status.value = JSONObject(value.status())
                        message.value = ""
                    }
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
        synchronized(this) { pending = null }
        val version=epoch.incrementAndGet(); clearHosts(); NativeRemote.stopSiteSession()
        status.value = JSONObject().put("state", "disconnected")
        // Cancellation must never wait for initialization or an ordinary UI job.
        starting.set(0); running.value = false
        val value = client ?: return
        value.cancel()
        scope.launch { connections.withLock { if (version == epoch.get() && client === value) try { value.disconnect() } catch (_: Exception) { message.value = "断开网络失败，请检查系统 VPN 状态" } } }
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
        scope.launch { try { value.close() } catch (_: Exception) { message.value = "网络引擎清理失败" } }
    }
}
