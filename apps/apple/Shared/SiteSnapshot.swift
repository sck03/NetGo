import Foundation

extension PeerHealth {
    var pathLabel: String {
        if path == "gateway" { return "经网关" }
        guard reachable else { return "等待握手" }
        let kind = ["relay": "中继", "direct": "直连"][path] ?? "路径未知"
        return kind + (latencyMs.map { " · \($0) ms" } ?? "")
    }
}

func dataSize(_ bytes: Int64) -> String {
    ByteCountFormatter.string(fromByteCount: bytes, countStyle: .binary)
}

// Decode the status off the main actor. Ignore unrelated fields and reject partial replies.
struct SiteSnapshot: Decodable, Equatable {
    struct Traffic: Decodable, Equatable {
        let ip: String
        let peers: [PeerHealth]
        let rx, tx, total_rx, total_tx: Int64
        let stats_stale: Bool
    }
    struct Resource: Decodable, Equatable {
        let name, protocolName, cidr: String
        enum CodingKeys: String, CodingKey {
            case name, cidr, ports
            case protocolName = "protocol"
        }
        let ports: [UInt16]
    }
    struct Lease: Decodable, Equatable {
        let id, user_id, expires_at: String
        let resources: [Resource]
    }
    let state, site_id, user_name, error, control_candidate: String
    let internet, remote_ready, remote_active: Bool
    let data: Traffic
    let lease: Lease?

    var active: Bool { ClientContract.activeStates.contains(state) && lease?.id.isEmpty == false }
    var ready: Bool { active && ClientContract.readyStates.contains(state) }
    var canBrowse: Bool { ready && remote_active && remote_ready && lease?.user_id.isEmpty == false }
    var resources: [String] {
        (lease?.resources ?? []).map {
            if $0.protocolName == "internet" {
                return $0.name + (internet ? " · 互联网出口已启用" : " · 互联网出口未启用")
            }
            let ports = $0.ports.map(String.init).joined(separator: ", ")
            return $0.name + " · " + $0.cidr + " · " + $0.protocolName.uppercased()
                + (ports.isEmpty ? "" : " " + ports)
        }
    }

    static func detail(_ code: String) -> String? {
        if code == "not_found" { return "未保存登录，请输入账号和密码" }
        let message = remoteAccessMessage(code)
        return message == code ? nil : message
    }

    var label: String {
        guard ClientContract.knownStates.contains(state) else { return "连接状态未知" }
        let label = remoteAccessMessage(state)
        guard state == "failed" || state == "recovering" else { return label }
        if let detail = Self.detail(error) { return label + " · " + detail }
        return state == "failed" ? label + " · 请检查网络和站点配置后重试" : label
    }
}
