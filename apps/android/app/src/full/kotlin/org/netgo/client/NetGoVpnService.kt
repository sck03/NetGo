package org.netgo.client

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.VpnService
import android.os.Build
import androidx.core.app.NotificationCompat
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.MutableStateFlow
import android.net.LinkProperties
import org.netgo.runtime.Client

class NetGoVpnService : VpnService() {
    @Volatile private var engine: Client? = null
    private val lifecycle = Any()
    private var destroyed = false
    private val serviceScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private lateinit var platform: VpnPlatform
    private lateinit var manager: ConnectivityManager
    private val linkRevision = MutableStateFlow(0L)
    private val tunnels = object : ConnectivityManager.NetworkCallback() {
        private val active = mutableSetOf<Network>()
        override fun onCapabilitiesChanged(network: Network, capabilities: NetworkCapabilities) {
            if (capabilities.ownerUid == applicationInfo.uid) active.add(network) else active.remove(network)
            NetGoRuntime.vpnPresent.value = active.isNotEmpty()
        }
        override fun onLost(network: Network) {
            active.remove(network)
            NetGoRuntime.vpnPresent.value = active.isNotEmpty()
        }
    }
    private val changes = object : ConnectivityManager.NetworkCallback() {
        private val links = linkedMapOf<Network, LinkProperties>()
        private fun publish() {
            platform.systemDns = links.values.firstNotNullOfOrNull { link ->
                link.dnsServers.mapNotNull { it.hostAddress }.takeIf { it.isNotEmpty() }
            }.orEmpty()
            NetGoRuntime.online.value = links.isNotEmpty()
            linkRevision.value++
        }
        override fun onLinkPropertiesChanged(network: Network, properties: LinkProperties) {
            if (links.put(network, properties) != properties) publish()
        }
        override fun onLost(network: Network) {
            if (links.remove(network) != null) publish()
        }
    }

    override fun onCreate() {
        super.onCreate(); platform = VpnPlatform(this); manager = getSystemService(ConnectivityManager::class.java)
        serviceScope.launch {
            NetGoRuntime.running.collect { active ->
                if (!active) withContext(Dispatchers.Main) { if (!NetGoRuntime.running.value) stopForeground(STOP_FOREGROUND_REMOVE) }
            }
        }
        serviceScope.launch {
            linkRevision.collectLatest { revision ->
                if (revision == 0L) return@collectLatest
                delay(350)
                if (NetGoRuntime.running.value) {
                    try { engine?.networkChanged(NetGoRuntime.online.value == true) }
                    catch (error: CancellationException) { throw error }
                    catch (_: Exception) { NetGoRuntime.message.value = "网络变化，正在等待站点恢复" }
                }
            }
        }
        manager.registerNetworkCallback(NetworkRequest.Builder().addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET).addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN).build(), changes)
        manager.registerNetworkCallback(NetworkRequest.Builder()
            .removeCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
            .addTransportType(NetworkCapabilities.TRANSPORT_VPN).build(), tunnels)
        serviceScope.launch {
            try {
                val value = Client.create(filesDir.absolutePath, platform)
                val accepted = synchronized(lifecycle) { if (destroyed) false else { engine=value; NetGoRuntime.attach(value); true } }
                if (!accepted) value.close()
            } catch (error: Exception) { synchronized(lifecycle) { if (!destroyed) NetGoRuntime.message.value = error.message ?: "客户端启动失败" } }
        }
    }
    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == "connect") {
            val request = NetGoRuntime.takeRequest(intent.getLongExtra("request", 0))
                ?: return START_NOT_STICKY
            if (requiresLocalNetworkPermission(this)) {
                NetGoRuntime.message.value = localNetworkPermissionDenied
                stopSelf()
                return START_NOT_STICKY
            }
            if (prepare(this) != null) { NetGoRuntime.message.value = "请先允许 VPN 连接"; stopSelf(); return START_NOT_STICKY }
            val notifications = getSystemService(NotificationManager::class.java)
            notifications.createNotificationChannel(NotificationChannel("netgo-vpn", "NetGo 网络连接", NotificationManager.IMPORTANCE_LOW))
            val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
            val notification = NotificationCompat.Builder(this, "netgo-vpn").setSmallIcon(R.drawable.ic_launcher_foreground).setContentTitle("NetGo").setContentText("网络连接运行中").setContentIntent(open).setOngoing(true).build()
            if (Build.VERSION.SDK_INT >= 34) startForeground(1, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SYSTEM_EXEMPTED) else startForeground(1, notification)
            NetGoRuntime.connect(request)
        }
        return START_NOT_STICKY
    }
    override fun onRevoke() { NetGoRuntime.disconnect(); stopSelf(); super.onRevoke() }
    override fun onDestroy() {
        synchronized(lifecycle) { destroyed=true; engine?.let { NetGoRuntime.detach(it) }; engine=null }
        serviceScope.cancel()
        manager.unregisterNetworkCallback(changes)
        manager.unregisterNetworkCallback(tunnels)
        NetGoRuntime.vpnPresent.value = false
        NetGoRuntime.online.value = null
        super.onDestroy()
    }
}
