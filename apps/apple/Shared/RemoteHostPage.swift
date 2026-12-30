import Foundation
import CoreFoundation

func siteDate(_ value: String) -> Date? {
    (try? Date(value, strategy: .iso8601))
        ?? (try? Date(value, strategy: Date.ISO8601FormatStyle(includingFractionalSeconds: true)))
}

struct HostItem: Identifiable, Equatable {
    let id: String
    let name: String
    let status: String
    let capabilities: Int
    var desktopScope: String = ""
    var connectError: String = ""
    var requireConsent: Bool? = nil
    var platform = ""
    var grantRevision: UInt64?
    var expiresAt = ""
    var ready: Bool { status == "ready" && capabilities & Int(ClientContract.view) != 0 && connectError.isEmpty }
    var expiration: String {
        if expiresAt.hasPrefix("0001-01-01T00:00:00") { return "长期有效" }
        guard let date = siteDate(expiresAt) else { return "有效期未知" }
        return DateFormatter.localizedString(from: date, dateStyle: .medium, timeStyle: .short) + " 到期"
    }
    var stateLabel: String {
        if !connectError.isEmpty { return remoteAccessMessage(connectError) }
        if status == "ready", !ready { return "未获观看权限" }
        return ["ready": "可连接", "busy": "正在使用", "offline": "主机失联",
                "vpn_disconnected": "VPN 未连接", "disabled": "共享已关闭"][status] ?? "状态未知"
    }
    var policyLabel: String {
        requireConsent.map { $0 ? "需本机确认" : "授权免确认" } ?? "确认方式未知"
    }
    var scopeLabel: String { desktopScope == "logged_in_user" ? "已登录用户桌面" : "桌面范围未知" }
    var label: String { [name, stateLabel, policyLabel, scopeLabel].joined(separator: " · ") }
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

    private static func error(_ code: String) -> NSError {
        NSError(domain: "NetGo", code: 1, userInfo: [NSLocalizedDescriptionKey: remoteAccessMessage(code)])
    }

    static func path(after: String, search: String) throws -> String {
        guard after.isEmpty || validID(after) else { throw error("remote_invalid_page") }
        let text = search.trimmingCharacters(in: .whitespacesAndNewlines)
        guard text.unicodeScalars.count <= ClientContract.maxHostSearchChars,
              !text.unicodeScalars.contains(where: { $0.properties.generalCategory == .control || $0.value == 0xfffd })
        else { throw error("remote_invalid_search") }
        var parameters = [String]()
        if !after.isEmpty { parameters.append("after=" + after) }
        if !text.isEmpty {
            let safe = CharacterSet(charactersIn: "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-._*")
            guard let encoded = text.addingPercentEncoding(withAllowedCharacters: safe) else { throw error("remote_invalid_search") }
            parameters.append("q=" + encoded.replacingOccurrences(of: "%20", with: "+"))
        }
        let base = "/netgo/v\(ClientContract.protocolVersion)/remote"
        return parameters.isEmpty ? base : base + "?" + parameters.joined(separator: "&")
    }

    private static func unsigned(_ value: Any?) -> UInt64? {
        guard let number = value as? NSNumber, CFGetTypeID(number) != CFBooleanGetTypeID(),
              !["d", "f"].contains(String(cString: number.objCType)) else { return nil }
        return UInt64(number.stringValue)
    }

    static func load(site: String, after: String, search: String = "",
                     request: ([String: Any]) throws -> Data) throws -> RemoteHostPage {
        let invalid = error("remote_invalid_page")
        let endpoint = try path(after: after, search: search)
        let raw = try request(["operation": "remote_command", "site": site, "method": "GET", "path": endpoint])
        guard let object = try? JSONSerialization.jsonObject(with: raw) as? [String: Any],
              let hosts = object["hosts"] as? [[String: Any]], hosts.count <= 50, let next = object["next_after"] as? String,
              next.isEmpty || (next > after && validID(next)) else { throw invalid }
        let items = try hosts.map { item -> HostItem in
            guard let id = item["id"] as? String, validID(id),
                  let raw = unsigned(item["capabilities"]), let caps = UInt32(exactly: raw) else { throw invalid }
            let revision = unsigned(item["grant_revision"])
            if item["grant_revision"] != nil && revision == nil { throw invalid }
            func text(_ key: String, default fallback: String = "") throws -> String {
                guard let value = item[key] else { return fallback }
                guard let string = value as? String else { throw invalid }
                return string
            }
            let consent = (item["require_consent"] as? NSNumber).flatMap { CFGetTypeID($0) == CFBooleanGetTypeID() ? $0.boolValue : nil }
            return try HostItem(id: id, name: text("name", default: id), status: text("status"), capabilities: Int(caps),
                                desktopScope: text("desktop_scope"), connectError: text("connect_error"), requireConsent: consent,
                                platform: text("platform"), grantRevision: revision, expiresAt: text("expires_at"))
        }
        return RemoteHostPage(changes: items, after: next)
    }
}

struct RemoteHostInventory {
    final class Query: @unchecked Sendable {
        let after: String
        let search: String
        private let lock = NSLock()
        private var cancelled = false
        init(after: String, search: String) { self.after = after; self.search = search }
        var active: Bool { lock.lock(); defer { lock.unlock() }; return !cancelled }
        func cancel() { lock.lock(); cancelled = true; lock.unlock() }
    }
    private var pending: Query?
    private var after = ""
    private(set) var items: [HostItem] = []
    var loading: Bool { pending != nil }
    var hasMore: Bool { !after.isEmpty }
    private(set) var search = ""

    mutating func reset(search text: String) {
        cancel()
        search = text
        after = ""
        items.removeAll()
    }

    mutating func begin(more: Bool, text: String = "") -> Query? {
        if text != search { reset(search: text) }
        guard !loading, !more || hasMore else { return nil }
        pending = Query(after: more ? after : "", search: text)
        return pending
    }

    mutating func cancel() {
        pending?.cancel()
        pending = nil
    }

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
