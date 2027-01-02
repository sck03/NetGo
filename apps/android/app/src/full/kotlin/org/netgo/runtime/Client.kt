package org.netgo.runtime

import android.util.Base64
import androidx.annotation.Keep
import org.json.JSONObject

// The Rust SDK calls these methods by name through JNI.
@Keep interface RemoteActivity { fun controlActive(): Boolean }
@Keep interface Platform {
    fun readKey(scope: String): ByteArray
    fun writeKey(scope: String, bytes: ByteArray)
    fun configureNative(settings: ByteArray): Long
    fun protectSocket(fd: Int): Boolean
}

@Keep
class Client private constructor(@Volatile private var handle: Long) {
    private external fun executeNative(handle: Long, request: ByteArray, active: RemoteActivity?): ByteArray
    private external fun cancelNative(handle: Long)
    private external fun closeNative(handle: Long): String

    private fun execute(request: JSONObject, active: RemoteActivity? = null): String {
        val current = handle
        check(current != 0L) { "client_closed" }
        val json = request.toString().encodeToByteArray()
        val result = try {
            executeNative(current, json, active).decodeToString()
        } finally {
            json.fill(0)
        }
        val value = runCatching { JSONObject(result) }.getOrNull()
        if (value != null && !value.has("state") && value.optString("error").isNotEmpty()) error(value.getString("error"))
        return result
    }
    fun status(): String = execute(JSONObject().put("operation", "status"))
    fun profiles(): String = execute(JSONObject().put("operation", "profiles"))
    fun importProfile(profile: String) { execute(JSONObject().put("operation", "import").put("profile", profile).put("trusted", false)) }
    fun importProfileTrusted(profile: String) { execute(JSONObject().put("operation", "import").put("profile", profile).put("trusted", true)) }
    fun connect(site: String, alias: String, password: String, replace: Boolean, internet: Boolean, remember: Boolean) {
        execute(JSONObject().put("operation", "connect").put("site", site)
            .put("alias", alias).put("password", password).put("remember", remember)
            .put("replace", replace).put("internet", internet))
    }
    fun restore(site: String) { execute(JSONObject().put("operation", "restore").put("site", site)) }
    fun forget(site: String) { execute(JSONObject().put("operation", "forget").put("site", site)) }
    fun disconnect() { execute(JSONObject().put("operation", "disconnect")) }
    fun remoteInventory(site: String, lease: String, after: String, search: String, active: RemoteActivity): String {
        // Reject malformed UTF-16 before JSON encoding can silently replace it.
        check(search.toByteArray().decodeToString() == search) { "remote_invalid_search" }
        return execute(JSONObject().put("operation", "remote_inventory").put("site", site)
            .put("lease", lease).put("after", after).put("search", search), active)
    }
    fun remoteContext(site: String): String = execute(JSONObject().put("operation", "remote_context").put("site", site))
    fun remoteCall(site: String, method: String, path: String, body: String, key: String, active: RemoteActivity?): String =
        execute(JSONObject().put("operation", "remote_command").put("site", site).put("method", method).put("path", path).put("body", body).put("idempotency", key), active)
    fun signPossession(site: String, message: ByteArray): ByteArray {
        val result = JSONObject(execute(JSONObject().put("operation", "sign_possession").put("site", site).put("message", Base64.encodeToString(message, Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING))))
        return Base64.decode(result.getString("signature"), Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING)
    }
    fun networkChanged(available: Boolean) { execute(JSONObject().put("operation", "network_changed").put("available", available)) }
    fun cancel() { val current = handle; if (current != 0L) cancelNative(current) }
    @Synchronized fun close() { val current = handle; if (current != 0L) { val failure = closeNative(current); if (failure.isNotEmpty()) error(failure); handle = 0 } }
    @Keep companion object {
        init { System.loadLibrary("netgo_sdk") }
        private external fun createNative(root: String, platform: Platform): Long
        fun create(root: String, platform: Platform): Client = Client(createNative(root, platform).also { check(it != 0L) { "client_initialization_failed" } })
    }
}
