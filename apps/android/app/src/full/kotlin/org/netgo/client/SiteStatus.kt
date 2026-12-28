package org.netgo.client

internal fun siteStatus(state: String, error: String? = null): String {
    val label = when (state) {
        "disconnected" -> "未连接"
        "connecting" -> "正在连接站点"
        "probing" -> "正在选择连接入口"
        "authenticating" -> "正在验证账号"
        "configuring" -> "正在配置系统 VPN"
        "degraded" -> "已连接 · 部分设备不可达"
        "negotiating" -> "正在建立网络连接"
        "connected" -> "已连接"
        "recovering" -> "正在恢复连接"
        "disconnecting" -> "正在断开连接"
        "failed" -> "连接失败"
        else -> "连接状态未知"
    }
    if (state != "recovering" && state != "failed") return label
    val detail = when (error) {
        "network_unavailable" -> "等待系统网络恢复"
        "not_found", "invalid_remembered_login" -> "没有已保存的登录信息，请输入账号和密码"
        "unattended_trust_changed" -> "站点身份已变化，请核对站点后重新登录"
        "unauthorized" -> "请核对账号和密码后重新登录"
        "forbidden" -> "当前账号无权连接，请联系管理员"
        "session_conflict" -> "连接数已达上限，请先断开其他连接或选择替换"
        "device_limit" -> "已达设备上限，请联系管理员移除旧设备"
        "session_ended" -> "连接已撤销或替换，请重新登录"
        "network_worker_stopped" -> "网络进程已停止，请重新连接"
        "internet_not_granted" -> "账号未获互联网出口权限，请关闭该选项"
        "internet_not_configured" -> "站点未启用互联网出口，请取消旁路由选项"
        "authentication_refresh_failed" -> "正在重试身份验证"
        "engine_recovering", "engine_connect_timeout" -> "请检查 VPN 权限和网络状态"
        "lease_expired" -> "连接已到期，请重新连接"
        "control_unavailable", "no_trusted_control_entry" -> "无法连接站点，请检查网络和站点配置"
        "rate_limited", "control_capacity_exceeded", "gateway_capacity_exceeded" -> "服务繁忙，请稍后重试"
        else -> if (state == "failed") "请检查网络和站点配置后重试" else return label
    }
    return "$label · $detail"
}
