package org.netgo.client

import android.content.Context
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.ViewModel

internal data class ConnectionRequest(val site: String, val alias: String, val password: String, val internet: Boolean, val replace: Boolean)

// Activity recreation retains only in-memory operations. Credentials are never
// written into a Bundle/SavedStateHandle; process death requires a fresh login.
internal class ClientViewModel : ViewModel() {
    var pending: ConnectionRequest? = null
    var documentPickerActive = false
    var remote by mutableStateOf<RemoteSessionState?>(null)
        private set

    fun openRemote(context: Context, site: String, host: String, viewOnly: Boolean, audio: Boolean) {
        closeRemote()
        remote = RemoteSessionState(context.applicationContext, site, host, viewOnly, audio)
    }

    fun closeRemote() {
        remote?.close()
        remote = null
        documentPickerActive = false
    }

    override fun onCleared() {
        pending = null
        closeRemote()
    }
}
