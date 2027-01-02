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
    override val message = NetGoRuntime.message
    var pending by mutableStateOf<ConnectionRequest?>(null)
    private var access: DirectoryAccess? = null
    private val recent = mutableStateMapOf<String, List<String>>()
    fun history(account: String) = recent[account].orEmpty()
    // Keep the draft across rotation or list recycling, never in a saved Bundle.
    private class Draft(val target: DirectoryAccess, val host: RemoteHost, val permissions: Int)
    private var draft by mutableStateOf<Draft?>(null)

    fun selected(target: DirectoryAccess) = draft?.takeIf { it.target == target }?.host
    fun permissions(target: DirectoryAccess, host: RemoteHost): Int =
        draft?.takeIf { it.target == target && it.host == host }?.permissions ?: (ClientContract.defaultPermissions and host.capabilities)

    fun select(target: DirectoryAccess, host: RemoteHost?, mask: Int? = null) {
        draft = host?.let { Draft(target, it, (mask ?: permissions(target, it)) and it.capabilities) }
    }


    fun observe(session: RemoteSessionState?, current: DirectoryAccess?, active: Boolean) {
        if (session == null || session.direct || session !== remote) return
        if (!active || current == null || current != access) {
            closeRemote()
        } else if (session.phase == RemotePhase.CONNECTED) {
            val ids = history(current.account)
            if (ids.firstOrNull() != session.host) {
                recent[current.account] = listOf(session.host) + ids.filterNot { it == session.host }.take(11)
            }
        }
    }

    fun connectHost(context: Context, target: DirectoryAccess, host: RemoteHost, permissions: Int) {
        val client = NetGoRuntime.client ?: return
        val status = NetGoRuntime.status.value
        val site = target.site
        if (remote != null || pendingDirect != null || target != status.directoryAccess() ||
            site != NetGoRuntime.selectedSite || !status.remoteReadyFor(site)) return
        val inventory = NetGoRuntime.directory.inventory.value
        if (inventory.loading || inventory.error.isNotEmpty() || host !in inventory.hosts ||
            !host.ready || permissions and host.capabilities != permissions) {
            message.value = "主机权限已变化，请重新选择。"
            return
        }
        access = target
        openRemote(context, site, host.id, permissions, SiteClient(site, client), host.platform)
    }

    fun closeSiteRemote() { if (remote?.direct == false) closeRemote() }

    override fun onCleared() {
        pending = null
        super.onCleared()
    }
}
