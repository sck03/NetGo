package org.netgo.client

import android.content.Context
import androidx.compose.runtime.*
import org.netgo.runtime.Client
import org.netgo.runtime.RemoteActivity

// Explicitly kept out of intents, logs and saved state.
internal class ConnectionRequest(
    val site: String, val alias: String = "", val password: String = "",
    val internet: Boolean = false, val replace: Boolean = false,
    val remember: Boolean = false, val restore: Boolean = false
)

private class SiteClient(private val site: String, private val client: Client) : SiteControl {
    override fun call(method: String, path: String, body: String, key: String, active: () -> Boolean): String {
        if (method == "CONTEXT") return client.remoteContext(site)
        return client.remoteCall(site, method, path, body, key, object : RemoteActivity {
            override fun controlActive() = active()
        })
    }
    override fun sign(message: ByteArray): ByteArray = client.signPossession(site, message)
}

internal class SiteViewModel : ClientViewModel() {
    var pending by mutableStateOf<ConnectionRequest?>(null)

    fun connectHost(context: Context, site: String, host: RemoteHost, permissions: Int) {
        val client = NetGoRuntime.client ?: return
        if (site != NetGoRuntime.selectedSite || !NetGoRuntime.status.value.remoteReadyFor(site)) return
        val current = NetGoRuntime.inventory.value.hosts.find { it.id == host.id } ?: return
        if (!current.ready || permissions and current.capabilities != permissions) {
            viewerMessage.value = "主机权限已变化，请重新选择。"
            return
        }
        openRemote(context, site, host.id, permissions, SiteClient(site, client))
    }

    fun closeSiteRemote() { if (remote?.direct == false) closeRemote() }
    override fun onCleared() {
        pending = null
        super.onCleared()
    }
}
