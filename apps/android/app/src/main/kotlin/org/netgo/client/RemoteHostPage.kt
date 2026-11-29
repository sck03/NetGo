package org.netgo.client

import org.json.JSONObject

data class RemoteHost(val id: String, val name: String, val status: String, val capabilities: Int) {
    val ready get() = status == "ready" && capabilities and 1 != 0
    val label get() = name + " · " + when (status) {
        "ready" -> "可连接"; "busy" -> "使用中"; "offline" -> "离线"; "vpn_offline" -> "VPN 未连接"; "disabled" -> "已停用"; else -> status
    }
}

data class RemoteHostPage(val hosts: List<RemoteHost>, val after: String) {
    companion object {
        private val cursor = Regex("[A-Za-z0-9_-]{1,128}")
        fun parse(raw: String, after: String): RemoteHostPage {
            val page = JSONObject(raw)
            val next = page.getString("next_after")
            check(next.isEmpty() || (next > after && cursor.matches(next))) { "remote_invalid_page" }
            val data = page.getJSONArray("hosts")
            val hosts = (0 until data.length()).mapNotNull { index ->
                val host = data.getJSONObject(index)
                val caps = host.getInt("available_capabilities")
                if (caps and 1 == 0) null else RemoteHost(host.getString("id"), host.getString("name"), host.optString("status", "offline"), caps)
            }
            return RemoteHostPage(hosts, next)
        }
    }
}
