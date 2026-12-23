import Foundation
import CoreFoundation

func remoteAccessMessage(_ code: String) -> String {
    switch code {
    case "remote_connected": return "远程桌面已连接"
    case "remote_waiting_consent": return "等待主机确认…"
    case "remote_invalid_invitation": return "邀请无效，请核对地址、端口和对方设备码"
    case "remote_host_identity_failed": return "对方设备身份不符，请重新核对邀请"
    case "remote_connect_failed": return "无法连接主机，请确认已开启共享且地址和端口可达"
    case "remote_bind_failed": return "无法开启共享，请确认本机地址可用且端口未被占用"
    case "remote_consent_denied": return "对方拒绝了连接或未在规定时间内确认"
    case "remote_handshake_timeout": return "连接确认超时，请稍后重试"
    case "remote_client_failed": return "无法启动远程桌面，请检查连接设置"
    case "remote_host_failed": return "无法启动桌面共享，请检查本机地址与权限"
    case "remote_capture_unavailable": return "无法采集桌面，请检查屏幕录制权限和桌面状态"
    case "remote_closed": return "连接已关闭"
    case "remote_disconnected": return "远程桌面已结束"
    case "remote_host_busy": return "对方正在使用远程桌面，请稍后刷新"
    case "remote_host_unavailable": return "对方暂不可连接，请检查 VPN 和桌面共享"
    case "remote_view_forbidden": return "当前账号没有观看权限"
    case "remote_invalid_page": return "主机列表响应无效，请刷新后重试"
    case "remote_clock_invalid", "remote_generation_invalid": return "服务端远控信息不完整，请同步更新服务端与客户端"
    case "remote_failed": return "远程桌面连接失败，请重试"
    case "remote_audio_unavailable": return "远程音频不可用"
    case "remote_decoder_backpressure", "remote_decoder_stalled": return "画面处理持续繁忙，连接已结束，请重试"
    case "remote_decoder_failed": return "无法解码远程画面，连接已结束"
    case "remote_decoder_unavailable": return "当前系统无法解码此远程画面"
    case "remote_input_result_timeout": return "对方未返回输入结果，连接已结束。请检查远端后再重试"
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
    private let changes: [HostItem]
    let after: String

    func merged(with previous: [HostItem] = []) -> [HostItem] {
        var order = previous.map(\.id)
        var byID = Dictionary(uniqueKeysWithValues: previous.map { ($0.id, $0) })
        for host in changes {
            if byID[host.id] == nil {
                guard host.capabilities & 1 != 0 else { continue }
                order.append(host.id)
            }
            byID[host.id] = host
        }
        return order.compactMap { byID[$0] }.filter { $0.capabilities & 1 != 0 }
    }

    private static func validID(_ value: String) -> Bool {
        (1...128).contains(value.utf8.count) && value.utf8.allSatisfy {
            (65...90).contains($0) || (97...122).contains($0) || (48...57).contains($0) || $0 == 45 || $0 == 95
        }
    }

    static func load(site: String, after: String, request: (String, String, String) throws -> String) throws -> RemoteHostPage {
        let invalid = NSError(domain: "NetGo", code: 1, userInfo: [NSLocalizedDescriptionKey: remoteAccessMessage("remote_invalid_page")])
        guard after.isEmpty || validID(after) else { throw invalid }
        let path = "/netgo/v2/remote" + (after.isEmpty ? "" : "?after=" + after)
        let data = try JSONSerialization.data(withJSONObject: ["Site": site, "Method": "GET", "Path": path, "Body": NSNull(), "Idempotency": ""])
        let raw = try request("POST", "/desktop/remote/call", String(decoding: data, as: UTF8.self))
        guard let object = try? JSONSerialization.jsonObject(with: Data(raw.utf8)) as? [String: Any],
              let hosts = object["hosts"] as? [[String: Any]], hosts.count <= 50, let next = object["next_after"] as? String,
              next.isEmpty || (next > after && validID(next)) else { throw invalid }
        let items = try hosts.map { item -> HostItem in
            guard let id = item["id"] as? String, validID(id), let number = item["available_capabilities"] as? NSNumber,
                  CFGetTypeID(number) != CFBooleanGetTypeID(), !CFNumberIsFloatType(number),
                  let caps = number as? UInt32 else { throw invalid }
            func text(_ key: String, default fallback: String = "") throws -> String {
                guard let value = item[key] else { return fallback }
                guard let string = value as? String else { throw invalid }
                return string
            }
            let consent = (item["require_consent"] as? NSNumber).flatMap { CFGetTypeID($0) == CFBooleanGetTypeID() ? $0.boolValue : nil }
            return try HostItem(id: id, name: text("name", default: id), status: text("status"), capabilities: Int(caps),
                                desktopScope: text("desktop_scope"), connectError: text("connect_error"), requireConsent: consent)
        }
        return RemoteHostPage(changes: items, after: next)
    }
}

struct RemoteHostInventory {
    final class Query: Sendable {
        let after: String
        init(after: String) { self.after = after }
    }
    private var pending: Query?
    private var after = ""
    private(set) var items: [HostItem] = []
    var loading: Bool { pending != nil }
    var hasMore: Bool { !after.isEmpty }

    mutating func begin(more: Bool) -> Query? {
        guard !loading, !more || hasMore else { return nil }
        pending = Query(after: more ? after : "")
        return pending
    }

    mutating func cancel() { pending = nil }

    // A cancelled reply cannot finish another request, even for the same cursor.
    mutating func finish(_ query: Query, page: RemoteHostPage? = nil) -> Bool {
        guard pending === query else { return false }
        pending = nil
        if let page {
            items = page.merged(with: query.after.isEmpty ? [] : items)
            after = page.after
        }
        return true
    }
}
