package org.netgo.client

import org.json.JSONObject

fun remoteAccessMessage(code: String): String = when (code) {
    "remote_access_disabled" -> "此账号未启用远程桌面，请联系管理员调整远控限额"
    "remote_session_limit" -> "远控连接数已达上限，请先结束已有连接"
    "remote_capacity_exceeded" -> "远控服务暂时繁忙，请稍后重试"
    else -> code
}

data class RemoteHost(val id: String, val name: String, val status: String, val capabilities: Int,
                      val desktopScope: String = "", val connectError: String = "") {
    val ready get() = status == "ready" && capabilities and 1 != 0 && connectError.isEmpty()
    val label get() = name + " · " + (if (connectError.isNotEmpty()) remoteAccessMessage(connectError) else when (status) {
        "ready" -> "可连接"; "busy" -> "使用中"; "offline" -> "离线"; "vpn_offline" -> "VPN 未连接"; "disabled" -> "已停用"; else -> status
    }) + " · " + if (desktopScope == "user_session") "已登录用户桌面" else "桌面范围未知"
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
                if (caps and 1 == 0) null else RemoteHost(host.getString("id"), host.getString("name"), host.optString("status", "offline"), caps,
                    host.optString("desktop_scope"), host.optString("connect_error"))
            }
            return RemoteHostPage(hosts, next)
        }
    }
}
