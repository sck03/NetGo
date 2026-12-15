import Foundation
import CoreFoundation

func remoteAccessMessage(_ code: String) -> String {
    switch code {
    case "remote_access_disabled": return "此账号未启用远程桌面，请联系管理员调整远控限额"
    case "remote_session_limit": return "远控连接数已达上限，请先结束已有连接"
    case "remote_capacity_exceeded": return "远控服务暂时繁忙，请稍后重试"
    default: return code
    }
}

struct HostItem: Identifiable {
    let id: String
    let name: String
    let status: String
    let capabilities: Int
    var desktopScope: String = ""
    var connectError: String = ""
    var requireConsent: Bool? = nil
    var ready: Bool { status == "ready" && capabilities & 1 != 0 && connectError.isEmpty }
    var label: String {
        let state = connectError.isEmpty ? (["ready": "可连接", "busy": "正在使用", "offline": "主机失联", "vpn_offline": "VPN 未连接", "disabled": "共享已关闭"][status] ?? "状态未知") : remoteAccessMessage(connectError)
        let policy = requireConsent.map { $0 ? "需本机确认" : "授权免确认" } ?? "确认方式未知"
        return name + " · " + state + " · " + policy + " · " + (desktopScope == "user_session" ? "已登录用户桌面" : "桌面范围未知")
    }
}

struct RemoteHostPage {
    let items: [HostItem]
    let after: String
    static func load(site: String, after: String, request: (String, String, String) throws -> String) throws -> RemoteHostPage {
        let path = "/netgo/v2/remote" + (after.isEmpty ? "" : "?after=" + after)
        let data = try JSONSerialization.data(withJSONObject: ["Site": site, "Method": "GET", "Path": path, "Body": NSNull(), "Idempotency": ""])
        let raw = try request("POST", "/desktop/remote/call", String(decoding: data, as: UTF8.self))
        guard let object = try JSONSerialization.jsonObject(with: Data(raw.utf8)) as? [String: Any],
              let hosts = object["hosts"] as? [[String: Any]], let next = object["next_after"] as? String,
              next.isEmpty || (next > after && next.range(of: "^[A-Za-z0-9_-]{1,128}$", options: .regularExpression) != nil) else {
            throw NSError(domain: "NetGo", code: 1, userInfo: [NSLocalizedDescriptionKey: "主机列表响应无效，请刷新后重试"])
        }
        let items = hosts.compactMap { item -> HostItem? in
            guard let id = item["id"] as? String, let caps = item["available_capabilities"] as? Int, caps & 1 != 0 else { return nil }
            let consent = (item["require_consent"] as? NSNumber).flatMap { CFGetTypeID($0) == CFBooleanGetTypeID() ? $0.boolValue : nil }
            return HostItem(id: id, name: item["name"] as? String ?? id, status: item["status"] as? String ?? "offline", capabilities: caps,
                            desktopScope: item["desktop_scope"] as? String ?? "", connectError: item["connect_error"] as? String ?? "", requireConsent: consent)
        }
        return RemoteHostPage(items: items, after: next)
    }
}
