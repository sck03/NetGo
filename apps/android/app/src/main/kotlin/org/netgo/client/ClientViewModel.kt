package org.netgo.client

import android.content.Context
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.ViewModel

internal data class ConnectionRequest(val site: String, val alias: String, val password: String, val internet: Boolean, val replace: Boolean)
internal data class DirectRequest(val invite: String, val capabilities: Int)

// Activity recreation retains only in-memory operations. Credentials are never
// written into a Bundle/SavedStateHandle; process death requires a fresh login.
internal class ClientViewModel : ViewModel() {
    var siteRequested by mutableStateOf(NetGoRuntime.client != null || NetGoRuntime.running.value)
    var pending: ConnectionRequest? = null
    var pendingDirect by mutableStateOf<DirectRequest?>(null)
    var directInvitation by mutableStateOf("")
    var documentPickerActive = false
    var remote by mutableStateOf<RemoteSessionState?>(null)
        private set

    fun openRemote(context: Context, site: String, host: String, capabilities: Int) {
        if (site != NetGoRuntime.selectedSite || !NetGoRuntime.status.value.remoteReadyFor(site) || remote != null) return
        pendingDirect = null
        remote = RemoteSessionState(context.applicationContext, site, host, capabilities)
    }

    fun openDirect(context: Context, request: DirectRequest) {
        if (remote != null || request.invite != directInvitation) return
        remote = RemoteSessionState(context.applicationContext, "", request.invite, request.capabilities, direct = true)
    }
    fun closeSiteRemote() { if (remote?.direct == false) closeRemote() }

    fun closeRemote() {
        remote?.close()
        remote = null
        documentPickerActive = false
    }

    override fun onCleared() {
        pending = null
        pendingDirect = null
        closeRemote()
    }
}
