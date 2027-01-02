package org.netgo.client

import android.content.Context
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.ViewModel
import kotlinx.coroutines.flow.MutableStateFlow

internal data class DirectRequest(
    val invite: String = "",
    val capabilities: Int = ClientContract.defaultPermissions,
    val platform: RemotePlatform = RemotePlatform.WINDOWS
)

// Activity recreation retains only in-memory operations. Credentials are never
// written into a Bundle/SavedStateHandle; process death requires a fresh login.
internal open class ClientViewModel : ViewModel() {
    open val message = MutableStateFlow("")
    var pendingDirect by mutableStateOf<DirectRequest?>(null)
        private set
    private var pendingPassword: ByteArray? = null

    fun beginDirect(request: DirectRequest, secret: ByteArray): Boolean {
        if (pendingDirect != null || remote != null || request != directDraft) {
            secret.fill(0)
            return false
        }
        pendingDirect = request
        pendingPassword = secret
        return true
    }

    // Keep the launcher occupied until its own result arrives. A later
    // permission response cannot consume a different request's password.
    fun cancelDirectPermission() {
        pendingPassword?.fill(0)
        pendingPassword = null
    }
    var directPermissionDenied by mutableStateOf(false)
        private set
    var directDraft by mutableStateOf(DirectRequest())
        private set
    fun editDirect(request: DirectRequest) {
        if (pendingDirect != null || remote != null) return
        directDraft = request
        directPermissionDenied = false
    }

    fun finishDirectPermission(granted: Boolean, connect: (DirectRequest, ByteArray) -> Unit) {
        val request = pendingDirect ?: return
        pendingDirect = null
        val password = pendingPassword ?: return
        pendingPassword = null
        if (request != directDraft || remote != null || !granted) {
            password.fill(0)
            directPermissionDenied = !granted
            return
        }
        editDirect(DirectRequest())
        connect(request, password)
    }

    fun finishDirectPermission(context: Context, granted: Boolean) {
        finishDirectPermission(granted) { request, password ->
            remote = RemoteSessionState(context.applicationContext, "", request.invite, request.capabilities,
                platform = request.platform.name, password = password)
        }
    }

    var recentDirect by mutableStateOf(emptyList<DirectRequest>())
        private set
    fun clearRecentDirect() { recentDirect = emptyList() }

    fun recordDirect(session: RemoteSessionState) {
        if (session !== remote || !session.direct || session.phase != RemotePhase.CONNECTED) return
        if (session.capabilities and ClientContract.view == 0) return
        val entry = DirectRequest(session.host, session.requested and session.capabilities, session.keyboardPlatform)
        recentDirect = listOf(entry) + recentDirect.filterNot { it.invite == entry.invite }.take(4)
    }
    var lastTransfers by mutableStateOf<TransferQueue?>(null)
        private set
    var documentPickerActive = false
    var documentPickerDeadline = 0L
    var remote by mutableStateOf<RemoteSessionState?>(null)
        private set

    protected fun openRemote(context: Context, site: String, host: String, capabilities: Int, control: SiteControl, platform: String) {
        if (remote != null || pendingDirect != null) return
        remote = RemoteSessionState(context.applicationContext, site, host, capabilities, control, platform)
    }

    fun closeRemote() {
        remote?.let { lastTransfers = it.queue; it.close() }
        remote = null
        documentPickerActive = false
        documentPickerDeadline = 0L
    }

    fun reconnectRemote() {
        val previous = remote?.takeIf { it.finished } ?: return
        if (previous.usedPassword) {
            closeRemote()
            editDirect(previous.retryDraft())
            return
        }
        lastTransfers = previous.queue
        previous.close()
        remote = previous.reconnect()
    }

    override fun onCleared() {
        cancelDirectPermission()
        pendingDirect = null
        closeRemote()
    }
}
