package org.netgo.client

import android.content.Context
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.ViewModel

internal data class DirectRequest(val invite: String, val capabilities: Int)

// Activity recreation retains only in-memory operations. Credentials are never
// written into a Bundle/SavedStateHandle; process death requires a fresh login.
internal open class ClientViewModel : ViewModel() {
    var pendingDirect by mutableStateOf<DirectRequest?>(null)
    var directInvitation by mutableStateOf("")
    var lastTransfers by mutableStateOf<TransferQueue?>(null)
        private set
    var documentPickerActive = false
    var remote by mutableStateOf<RemoteSessionState?>(null)
        private set

    protected fun openRemote(context: Context, site: String, host: String, capabilities: Int, control: SiteControl) {
        if (remote != null) return
        pendingDirect = null
        remote = RemoteSessionState(context.applicationContext, site, host, capabilities, control)
    }

    fun openDirect(context: Context, request: DirectRequest) {
        if (remote != null || request.invite != directInvitation) return
        remote = RemoteSessionState(context.applicationContext, "", request.invite, request.capabilities)
    }

    fun closeRemote() {
        remote?.let { lastTransfers = it.queue; it.close() }
        remote = null
        documentPickerActive = false
    }

    override fun onCleared() {
        pendingDirect = null
        closeRemote()
    }
}
