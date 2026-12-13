package org.netgo.client

import kotlinx.coroutines.*
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.json.JSONArray
import org.json.JSONObject
import org.netgo.runtime.mobile.Client
import java.util.concurrent.atomic.AtomicLong

object NetGoRuntime {
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    @Volatile var client: Client? = null
        private set
    val message = MutableStateFlow("正在准备客户端…")
    val profiles = MutableStateFlow<List<Pair<String, String>>>(emptyList())
    val hosts = MutableStateFlow<List<RemoteHost>>(emptyList())
    val hostsLoading = MutableStateFlow(false)
    val hostsHaveMore = MutableStateFlow(false)
    private var hostAfter = ""
    @Synchronized private fun clearHosts() {
        hostRequest.incrementAndGet(); hosts.value = emptyList()
        hostAfter = ""; hostsLoading.value = false; hostsHaveMore.value = false
    }
    val status = MutableStateFlow(JSONObject().put("state", "disconnected"))
    private val connections = Mutex()
    private val epoch = AtomicLong()
    private val hostRequest = AtomicLong()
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
                        lastWire = wire
                        lastSnapshot = next
                        status.value = next
                        val state = next.optString("state")
                        if (starting.get() == 0L && (state == "disconnected" || state == "failed")) running.value = false
                        if (!next.optBoolean("remote_active")) { clearHosts(); NativeRemote.stopCurrent() }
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
                        message.value = error.message ?: "暂时无法读取连接状态"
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
    fun importProfile(text: String, approved: Boolean = false) = execute { if (approved) it.importProfileTrusted(text) else it.importProfile(text); refreshProfiles(it); message.value = "站点已导入" }
    fun connect(site: String, alias: String, password: String, internet: Boolean, replace: Boolean) {
        selectedSite = site
        val version = epoch.incrementAndGet()
        starting.set(version); running.value = true; clearHosts()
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
                if (version == epoch.get()) { running.value = false; message.value = error.message ?: "连接失败" }
            } finally { starting.compareAndSet(version, 0) }
        }
    }
    fun disconnect() {
        val version=epoch.incrementAndGet(); clearHosts(); NativeRemote.stopCurrent()
        // Cancellation must never wait for initialization or an ordinary UI job.
        starting.set(0); running.value = false
        val value = client ?: return
        value.cancel()
        scope.launch { connections.withLock { if (version == epoch.get() && client === value) runCatching { value.disconnect() } } }
    }
    fun refreshHosts() = loadHosts(false)
    fun loadMoreHosts() = loadHosts(true)
    @Synchronized private fun loadHosts(more: Boolean) {
        if (hostsLoading.value || !status.value.optBoolean("remote_ready") || (more && !hostsHaveMore.value)) return
        val site = selectedSite; val version = epoch.get(); val request = hostRequest.incrementAndGet()
        val after = if (more) hostAfter else ""
        hostsLoading.value = true
        val job = execute { client ->
            try {
                val path = "/netgo/v2/remote" + if (after.isEmpty()) "" else "?after=$after"
                val page = RemoteHostPage.parse(client.remoteCall(site, "GET", path, "", "", null), after)
                synchronized(this) {
                    if (version == epoch.get() && request == hostRequest.get() && this.client === client) {
                        hosts.value = ((if (more) hosts.value else emptyList()) + page.hosts).distinctBy { it.id }
                        hostAfter = page.after; hostsHaveMore.value = page.after.isNotEmpty()
                        if (hosts.value.isEmpty()) message.value = if (page.after.isEmpty()) "暂无已授权主机" else "本页暂无可观看主机，可继续加载"
                    }
                }
            } finally {
                synchronized(this) { if (request == hostRequest.get()) hostsLoading.value = false }
            }
        }
        // Initialization can fail before execute invokes its action.
        job.invokeOnCompletion { synchronized(this) { if (request == hostRequest.get()) hostsLoading.value = false } }
    }
    @Synchronized fun detach(value: Client) {
        value.cancel()
        if (client === value) {
            epoch.incrementAndGet(); starting.set(0); running.value=false; clearHosts(); NativeRemote.stopCurrent(); polling?.cancel(); polling=null; client=null
            status.value=JSONObject().put("state", "disconnected")
        }
        scope.launch { runCatching { value.close() } }
    }
}
