package org.netgo.client

import org.json.JSONException
import org.json.JSONObject

internal fun JSONObject.remoteActiveFor(site: String) =
    site.isNotEmpty() && opt("site_id") == site && opt("remote_active") == true

internal fun JSONObject.remoteReadyFor(site: String) = remoteActiveFor(site) && opt("remote_ready") == true

fun remoteAccessMessage(code: String): String = when (code) {
    "remote_connected" -> "远程桌面已连接"
    "remote_waiting_consent" -> "等待主机确认…"
    "remote_invalid_invitation" -> "邀请无效，请核对地址、端口和对方设备码"
    "remote_host_identity_failed" -> "对方设备身份不符，请重新核对邀请"
    "remote_connect_failed" -> "无法连接主机，请确认已开启共享且地址和端口可达"
    "remote_bind_failed" -> "无法开启共享，请确认本机地址可用且端口未被占用"
    "remote_consent_denied" -> "对方拒绝了连接或未在规定时间内确认"
    "remote_handshake_timeout" -> "连接确认超时，请稍后重试"
    "remote_client_failed" -> "无法启动远程桌面，请检查连接设置"
    "remote_host_failed" -> "无法启动桌面共享，请检查本机地址与权限"
    "remote_capture_unavailable" -> "无法采集桌面，请检查屏幕录制权限和桌面状态"
    "remote_closed" -> "连接已关闭"
    "remote_disconnected" -> "远程桌面已结束"
    "remote_host_busy" -> "对方正在使用远程桌面，请稍后刷新"
    "remote_host_unavailable" -> "对方暂不可连接，请检查 VPN 和桌面共享"
    "remote_view_forbidden" -> "当前账号没有观看权限"
    "remote_invalid_page" -> "主机列表响应无效，请刷新后重试"
    "remote_clock_invalid", "remote_generation_invalid" -> "服务端远控信息不完整，请同步更新服务端与客户端"
    "remote_failed" -> "远程桌面连接失败，请重试"
    "remote_audio_unavailable" -> "远程音频不可用"
    "remote_decoder_stalled", "remote_decoder_backpressure" -> "画面处理持续繁忙，连接已结束，请重试"
    "remote_decoder_failed" -> "无法解码远程画面，连接已结束"
    "remote_decoder_unavailable" -> "当前系统无法解码此远程画面"
    "remote_input_result_timeout" -> "对方未返回输入结果，连接已结束。请检查远端后再重试"
    "remote_access_disabled" -> "此账号未启用远程桌面，请联系管理员调整远控限额"
    "remote_session_limit" -> "远控连接数已达上限，请先结束已有连接"
    "remote_capacity_exceeded" -> "远控服务暂时繁忙，请稍后重试"
    else -> code
}

data class RemoteHost(val id: String, val name: String, val status: String, val capabilities: Int,
                      val desktopScope: String = "", val connectError: String = "", val requireConsent: Boolean? = null) {
    private val consent get() = when (requireConsent) { true -> "需本机确认"; false -> "授权免确认"; null -> "确认方式未知" }
    val ready get() = status == "ready" && capabilities and 1 != 0 && connectError.isEmpty()
    val label get() = name + " · " + (if (connectError.isNotEmpty()) remoteAccessMessage(connectError) else when (status) {
        "ready" -> "可连接"; "busy" -> "正在使用"; "offline" -> "主机失联"; "vpn_offline" -> "VPN 未连接"; "disabled" -> "共享已关闭"; else -> "状态未知"
    }) + " · $consent · " + if (desktopScope == "user_session") "已登录用户桌面" else "桌面范围未知"
}

class RemoteHostPage private constructor(private val changes: List<RemoteHost>, val after: String) {
    fun merged(previous: List<RemoteHost> = emptyList()): List<RemoteHost> {
        val byId = previous.associateByTo(linkedMapOf()) { it.id }
        for (host in changes) {
            if (host.capabilities and 1 != 0 || host.id in byId) byId[host.id] = host
        }
        return byId.values.filter { it.capabilities and 1 != 0 }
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
                val caps = host.opt("available_capabilities")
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
