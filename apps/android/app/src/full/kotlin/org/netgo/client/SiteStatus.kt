package org.netgo.client

import org.json.JSONObject

internal fun siteStatus(state: String, error: String? = null): String {
    if (state !in ClientContract.knownStates) return "连接状态未知"
    val label = remoteAccessMessage(state)
    if (state != "recovering" && state != "failed") return label
    val detail = when (error) {
        "not_found" -> "未保存登录，请输入账号和密码"
        null, "" -> null
        else -> remoteAccessMessage(error).takeUnless { it == error }
    }
    return when {
        detail != null -> "$label · $detail"
        state == "failed" -> "$label · 请检查网络和站点配置后重试"
        else -> label
    }
}

internal fun JSONObject.resourceTarget(internet: Boolean): String {
    val protocol = optString("protocol")
    if (protocol == "internet") return if (internet) "互联网出口已启用" else "互联网出口未启用"
    val ports = optJSONArray("ports")
    val names = if (ports == null || ports.length() == 0) "" else
        (0 until ports.length()).joinToString(", ", prefix = " · ") { ports.getInt(it).toString() }
    return "${optString("cidr")} · ${protocol.uppercase()}$names"
}
