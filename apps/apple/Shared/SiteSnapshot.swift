import Foundation

extension PeerHealth {
    var pathLabel: String {
        guard reachable else { return "等待握手" }
        let kind = ["relay": "中继", "direct": "直连"][path] ?? "路径未知"
        return kind + (latencyMs.map { " · \($0) ms" } ?? "")
    }
}

func dataSize(_ bytes: Int64) -> String {
    ByteCountFormatter.string(fromByteCount: bytes, countStyle: .binary)
}

// Decode the status off the main actor. Ignore unrelated fields and reject partial replies.
struct SiteSnapshot: Decodable {
    struct Traffic: Decodable, Equatable {
        let ip: String
        let peers: [PeerHealth]
        let rx, tx, total_rx, total_tx: Int64
        let stats_stale: Bool
    }
    struct Resource: Decodable {
        let name, protocolName, cidr: String
        enum CodingKeys: String, CodingKey {
            case name, cidr
            case protocolName = "protocol"
        }
    }
    struct Lease: Decodable { let resources: [Resource] }
    let state, site_id, error, control_candidate: String
    let internet, remote_ready, remote_active: Bool
    let data: Traffic
    let lease: Lease?

    var resources: [String] {
        (lease?.resources ?? []).map {
            if $0.protocolName == "internet" {
                return $0.name + (internet ? " · 互联网出口已启用" : " · 互联网出口未启用")
            }
            return $0.name + " · " + $0.cidr + " · " + $0.protocolName.uppercased()
        }
    }

    var label: String {
        if let detail = Self.errors[error] { return detail }
        switch state {
        case "connected": return "已连接"
        case "degraded": return "已连接 · 部分设备不可达"
        case "probing": return "正在选择入口"
        case "connecting": return "正在连接"
        case "configuring": return "正在配置系统 VPN"
        case "negotiating": return "正在建立网络路径"
        case "recovering": return "正在恢复连接"
        case "authenticating": return "正在登录"
        case "disconnecting": return "正在断开"
        case "failed": return "连接失败，请检查网络与站点配置"
        case "disconnected": return "未连接"
        default: return "无法识别的连接状态"
        }
    }

    static let errors = [
        "network_unavailable": "等待系统网络恢复",
        "not_found": "未保存登录，请输入账号和密码",
        "invalid_remembered_login": "已保存的登录已失效，请重新登录",
        "unattended_trust_changed": "站点身份已变化，请核对站点并重新登录",
        "authentication_refresh_failed": "正在重试身份验证",
        "rate_limited": "服务繁忙，请稍后重试",
        "session_conflict": "连接数已达上限，可在连接选项中选择替换",
        "unauthorized": "账号或密码不正确",
        "forbidden": "账号无连接权限，请联系管理员",
        "device_limit": "设备已达上限，请联系管理员移除旧设备",
        "network_worker_stopped": "网络进程已停止，请重新连接",
        "internet_not_granted": "未获互联网出口授权，请关闭该选项",
        "internet_not_configured": "站点尚未启用互联网出口",
        "session_ended": "会话已撤销或替换，请重新登录",
        "lease_expired": "连接已到期，请重新登录",
        "no_trusted_control_entry": "找不到可用站点入口，请检查站点配置",
        "control_unavailable": "暂时无法连接站点",
        "profile_revision_rollback": "配置版本过旧，请从服务器重新导出",
        "profile_revision_conflict": "同一版本的配置内容不一致",
        "invalid_profile": "配置无效，请重新导入"
    ]
}
