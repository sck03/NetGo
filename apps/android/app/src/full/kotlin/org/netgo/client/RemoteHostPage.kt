package org.netgo.client

import org.json.JSONException
import org.json.JSONObject

internal fun JSONObject.remoteActiveFor(site: String) =
    site.isNotEmpty() && opt("site_id") == site && opt("remote_active") == true && optString("state") in ClientContract.activeStates

internal fun JSONObject.remoteReadyFor(site: String) = remoteActiveFor(site) && opt("remote_ready") == true && optString("state") in ClientContract.readyStates

data class RemoteHost(val id: String, val name: String, val status: String, val capabilities: Int,
                      val desktopScope: String = "", val connectError: String = "", val requireConsent: Boolean? = null) {
    private val consent get() = when (requireConsent) { true -> "需本机确认"; false -> "授权免确认"; null -> "确认方式未知" }
    val ready get() = status == "ready" && capabilities and ClientContract.view != 0 && connectError.isEmpty()
    val availability get() = if (connectError.isNotEmpty()) remoteAccessMessage(connectError) else when (status) {
        "ready" -> "可连接"; "busy" -> "正在使用"; "offline" -> "主机失联"; "vpn_disconnected" -> "VPN 未连接"; "disabled" -> "共享已关闭"; else -> "状态未知"
    }
    val label get() = "$name · $availability · $consent · " + if (desktopScope == "logged_in_user") "已登录用户桌面" else "桌面范围未知"
}

class RemoteHostPage private constructor(private val changes: List<RemoteHost>, val after: String) {
    fun merged(previous: List<RemoteHost> = emptyList()): List<RemoteHost> {
        val byId = previous.associateByTo(linkedMapOf()) { it.id }
        for (host in changes) {
            if (host.capabilities and ClientContract.view != 0 || host.id in byId) byId[host.id] = host
        }
        return byId.values.filter { it.capabilities and ClientContract.view != 0 }
    }

    companion object {
        private val cursor = Regex("[A-Za-z0-9_-]{1,128}")
        private fun JSONObject.text(key: String, fallback: String = ""): String {
            val value = opt(key) ?: return fallback
            check(value is String) { "remote_invalid_page" }
            return value
        }

        fun parse(raw: String, after: String): RemoteHostPage = try {
            check(after.isEmpty() || cursor.matches(after)) { "remote_invalid_page" }
            val page = JSONObject(raw)
            val next = page.opt("next_after")
            check(next is String && (next.isEmpty() || (next > after && cursor.matches(next)))) { "remote_invalid_page" }
            val data = page.getJSONArray("hosts")
            check(data.length() <= 50) { "remote_invalid_page" }
            val hosts = (0 until data.length()).map { index ->
                val host = data.getJSONObject(index)
                val id = host.opt("id")
                val caps = host.opt("capabilities")
                check(id is String && cursor.matches(id) && caps is Number && (caps is Int || caps is Long) &&
                    caps.toLong() in 0L..0xffffffffL) { "remote_invalid_page" }
                RemoteHost(id, host.text("name", id), host.text("status"), caps.toInt(),
                    host.text("desktop_scope"), host.text("connect_error"), host.opt("require_consent") as? Boolean)
            }
            RemoteHostPage(hosts, next)
        } catch (error: JSONException) {
            throw IllegalStateException("remote_invalid_page", error)
        }
    }
}

data class RemoteHostInventory(val hosts: List<RemoteHost> = emptyList(), private val after: String = "", val pending: Query? = null) {
    class Query(val after: String)
    val loading get() = pending != null
    val hasMore get() = after.isNotEmpty()

    fun begin(more: Boolean): RemoteHostInventory? {
        if (loading || (more && !hasMore)) return null
        return copy(pending = Query(if (more) after else ""))
    }

    fun finish(query: Query, page: RemoteHostPage? = null): RemoteHostInventory {
        if (pending !== query) return this
        if (page == null) return copy(pending = null)
        return RemoteHostInventory(page.merged(if (query.after.isEmpty()) emptyList() else hosts), page.after)
    }
}
