package org.netgo.runtime

import android.util.Base64
import org.json.JSONObject

interface RemoteActivity { fun controlActive(): Boolean }
interface Platform {
    fun readKey(scope: String): ByteArray
    fun writeKey(scope: String, bytes: ByteArray)
    fun configureInterface(address: String, address6: String, mtu: Long, dns: String, search: String, routes: String): Long
    fun configureDNS(dns: String)
    fun protectSocket(fd: Int): Boolean
    fun networkDNS(): String
    fun updateAddr(address: String)
    fun iFaces(): String
    fun configureNative(settings: String): Long {
        val value = JSONObject(settings)
        val dns = value.optJSONArray("dns")
        val servers = if (dns != null && dns.length() > 0) (0 until dns.length()).joinToString(";") { dns.getString(it) } else networkDNS()
        configureDNS(servers)
        val routes = value.getJSONArray("routes")
        return configureInterface("${value.getString("address")}/${value.getInt("prefix")}", "", 1280, servers, "", (0 until routes.length()).joinToString(";") { routes.getString(it) })
    }
}

class Client private constructor(@Volatile private var handle: Long) {
    private external fun executeNative(handle: Long, request: String, active: RemoteActivity?): String
    private external fun cancelNative(handle: Long)
    private external fun closeNative(handle: Long): String

    private fun execute(request: JSONObject, active: RemoteActivity? = null): String {
        val current = handle
        check(current != 0L) { "client_closed" }
        val result = executeNative(current, request.toString(), active)
        val value = runCatching { JSONObject(result) }.getOrNull()
        if (value != null && !value.has("state") && value.optString("error").isNotEmpty()) error(value.getString("error"))
        return result
    }
    fun status(): String = execute(JSONObject().put("operation", "status"))
    fun profiles(): String = execute(JSONObject().put("operation", "profiles"))
    fun importProfile(profile: String) { execute(JSONObject().put("operation", "import").put("profile", profile).put("trusted", false)) }
    fun importProfileTrusted(profile: String) { execute(JSONObject().put("operation", "import").put("profile", profile).put("trusted", true)) }
    fun connectMode(site: String, alias: String, password: String, replace: Boolean, internet: Boolean) {
        execute(JSONObject().put("operation", "connect").put("site", site).put("alias", alias).put("password", password).put("replace", replace).put("internet", internet))
    }
    fun disconnect() { execute(JSONObject().put("operation", "disconnect")) }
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
    companion object {
        init { System.loadLibrary("netgo-remote-jni") }
        private external fun createNative(root: String, platform: Platform): Long
        fun create(root: String, platform: Platform): Client = Client(createNative(root, platform).also { check(it != 0L) { "client_initialization_failed" } })
    }
}
object Mobile {
    fun newClient(root: String, platform: Platform, apiLevel: Long, deviceName: String): Client {
        require(apiLevel >= 31 && deviceName.isNotBlank())
        return Client.create(root, platform)
    }
}
