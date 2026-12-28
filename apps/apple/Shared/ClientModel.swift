import Foundation
import CryptoKit
import UIKit
import SwiftUI
import NetGoApple

struct SiteItem: Identifiable, Equatable {
    let id: String
    let name: String
    let raw: String
    let importID: String
    var trusted = false

    static func sameAuthority(_ old: [String: Any], _ next: [String: Any]) -> Bool {
        old["Origin"] as? String == next["Origin"] as? String &&
        old["CA"] as? String == next["CA"] as? String
    }
}
@MainActor final class ClientModel: ObservableObject {
    @Published var sites: [SiteItem] = []
    @Published private var inventory = RemoteHostInventory()
    var hosts: [HostItem] { inventory.items }
    var hostsLoading: Bool { inventory.loading }
    var hostsHaveMore: Bool { inventory.hasMore }
    private func clearHosts() { inventory = RemoteHostInventory() }
    @Published var selected = "" {
        didSet {
            guard selected != oldValue else { return }
            siteRequest = 1
            replaceSessions = false
            internet = false
            alias = ""
            password = ""
            if oldValue.isEmpty { invalidate() } else { disconnect() }
        }
    }
    @Published var replaceSessions = false
    @Published var resources: [String] = []
    private var epoch: UInt64 = 0
    private var refreshEpoch: UInt64?
    var systemPhase: (() -> SystemTunnelPhase)?
    private var lastSystemPhase: SystemTunnelPhase?
    private var connectionSummary = ""
    private var remoteActive = false
    private func invalidate() {
        epoch &+= 1
        clearHosts()
        traffic = ""
        resources = []
        connected = false
        remoteReady = false
        remoteActive = false
        stopRemote()
    }
    @Published private(set) var transfers = RemoteTransferAccess()
    var remoteCapabilities: UInt32 { transfers.capabilities }
    private func updatePermissions(_ bits: UInt32) {
        transfers.update(bits)
        if bits & 32 == 0 { transferFiles = [] }
        if bits == 0 { videoStats = "" }
        if bits & 2 == 0 { textInput.interrupt() }
    }
    @Published private(set) var directDevice = DirectDevice()
    func retryDirectIdentity() {
        if directDevice.policy == nil { directDevice=DirectDevice() }
    }
    @Published var directRequest: UInt32 = 1
    enum ViewerSource { case direct, site }
    @Published private(set) var viewerSource: ViewerSource?
    @Published var viewerMessage = ""
    var viewing: Bool { viewerSource != nil }

    private func beginViewing(_ source: ViewerSource) {
        updatePermissions(0)
        viewerSource = source
        viewerMessage = "正在连接…"
    }
    func viewDirect(_ invitation: String) {
        let value = invitation.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !viewing, directDevice.destination(value) != nil else {
            message = "请粘贴完整直连邀请"; return
        }
        beginViewing(.direct)
        viewer.control = nil
        viewer.start(site: "", host: value, requestedCapabilities: directRequest, direct: directDevice)
        directRequest = 1
    }
    func stopViewer() {
        guard viewing else { return }
        viewerSource = nil
        viewerMessage = "已结束观看"
        viewer.stop()
        updatePermissions(0)
    }
    private func stopRemote() {
        if viewerSource == .site { stopViewer() }
    }
    @Published var alias = ""
    @Published var password = ""
    @Published var message = "未连接"
    @Published var connected = false
    @Published var remoteReady = false
    @Published var internet = false
    @Published var confirmTrust = false
    @Published private(set) var importSummary = ""
    @Published private(set) var trustChanged = false
    private var pendingImport: SiteItem?
    let viewer = RemoteViewer()
    let textInput = RemoteTextInput()
    @Published var transferFiles:[String] = []
    @Published private(set) var videoStats = ""
    @Published var siteRequest: UInt32 = 1
    private var selectedUpload:URL?
    private var uploadScoped = false
    let downloads = RemoteDownloads()
    var request: ((String,String,String) throws -> String)?
    var remoteRequest: RemoteRequest?
    var connectAction: ((SiteItem,String,String,Bool,Bool) -> Void)?
    var disconnectAction: (() -> Void)?
    private var timer: Timer?
    private var visible = true
    @Published private(set) var traffic = ""

    private static func trafficSummary(_ status: [String:Any]) -> String {
        guard let data = status["data"] as? [String:Any] else { return "" }
        let candidate = status["control_candidate"] as? String ?? ""
        let ip = data["ip"] as? String ?? ""
        let entrance = candidate.isEmpty ? ip : "\(ip) · 控制入口 \(candidate)"
        let route = ["direct": "直连", "relay": "中继"][data["path"] as? String ?? ""] ?? "等待连接"
        func kib(_ key: String) -> Int64 { ((data[key] as? NSNumber)?.int64Value ?? 0) / 1024 }
        let freshness = data["stats_stale"] as? Bool == true ? "（上次统计）" : ""
        return "\(entrance) · \(route) · 接收 / 发送（KiB）\(freshness)\n本周期 \(kib("rx")) / \(kib("tx")) · 累计 \(kib("total_rx")) / \(kib("total_tx"))"
    }

    func setVisible(_ value: Bool) {
        visible = value
        timer?.invalidate()
        timer = Timer.scheduledTimer(withTimeInterval: value ? 2 : 15, repeats: true) { [weak self] _ in
            Task { @MainActor in self?.refreshIfNeeded() }
        }
        if value { refresh() }
    }

    private func refreshIfNeeded() {
        if visible || connected { refresh() }
    }


    init() {
        let defaults = UserDefaults.standard
        let ids = defaults.dictionary(forKey: "siteImportIDs") ?? [:]
        let trusted = Set(defaults.stringArray(forKey: "trustedSites") ?? [])
        sites = (defaults.stringArray(forKey: "sites") ?? []).compactMap { raw in
            guard let object = try? JSONSerialization.jsonObject(with: Data(raw.utf8)) as? [String:Any],
                  let id = object["ID"] as? String else { return nil }
            return SiteItem(id: id, name: object["Name"] as? String ?? id, raw: raw,
                            importID: ids[id] as? String ?? UUID().uuidString, trusted: trusted.contains(id))
        }
        let saved = defaults.string(forKey: "remoteSite")
        selected = sites.first { $0.id == saved }?.id ?? sites.first?.id ?? ""
        viewer.ended = { [weak self] in self?.viewerSource = nil }
        viewer.changed = { [weak self] text in self?.viewerMessage = text }
        textInput.changed = { [weak self] text in self?.viewerMessage = text }
        viewer.event = { [weak self] value,current in self?.exchangeEvent(value,current:current) }
        viewer.permissionsChanged = { [weak self] bits in self?.updatePermissions(bits) }
    }
    private var importGeneration: UInt64 = 0
    func importSite(from url: URL) {
        importGeneration &+= 1
        let version = importGeneration
        message = "读取站点文件…"
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let result = Result<Data, Error> {
                let allowed = url.startAccessingSecurityScopedResource()
                defer { if allowed { url.stopAccessingSecurityScopedResource() } }
                let file = try FileHandle(forReadingFrom: url)
                defer { try? file.close() }
                var data = Data()
                while let chunk = try file.read(upToCount: min(8192, 1_048_577 - data.count)), !chunk.isEmpty {
                    data.append(chunk)
                    guard data.count <= 1_048_576 else {
                        throw NSError(domain: "NetGo", code: 1, userInfo: [NSLocalizedDescriptionKey: "站点配置不能超过 1 MiB"])
                    }
                }
                return data
            }
            Task { @MainActor in
                guard let self = self, self.importGeneration == version else { return }
                switch result {
                case .success(let data): self.importSite(data)
                case .failure(let error): self.message = error.localizedDescription
                }
            }
        }
    }
    func importSite(_ data: Data) {
        importGeneration &+= 1
        guard !connected else { message = "请先断开站点连接"; return }
        guard data.count <= 1_048_576 else { message = "站点配置不能超过 1 MiB"; return }
        let valid = data.withUnsafeBytes { (bytes: UnsafeRawBufferPointer) in
            ng_profile_validate(bytes.bindMemory(to: UInt8.self).baseAddress, bytes.count) == 0
        }
        guard valid, let raw = String(data: data, encoding: .utf8),
              let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let id = object["ID"] as? String, !id.isEmpty,
              let name = object["Name"] as? String, !name.isEmpty,
              let origin = object["Origin"] as? String,
              let ca = object["CA"] as? String,
              let revision = object["ConfigRevision"] as? UInt64 else {
            message = "请选择有效的站点配置文件"; return
        }
        var changed = false
        if let previous = sites.first(where: { $0.id == id }),
           let old = try? JSONSerialization.jsonObject(with: Data(previous.raw.utf8)) as? [String:Any] {
            let oldRevision = old["ConfigRevision"] as? UInt64 ?? 0
            guard revision >= oldRevision else { message = "配置版本过旧，请从服务器重新导出"; return }
            guard revision != oldRevision || NSDictionary(dictionary: old).isEqual(to: object) else {
                message = "同一版本的配置内容不一致"; return
            }
            changed = !SiteItem.sameAuthority(old, object) || previous.trusted
        }
        let digest = SHA256.hash(data: Data(ca.utf8)).map { String(format: "%02x", $0) }.joined()
        trustChanged = changed
        importSummary = "\(name) · 版本 \(revision)\n\(origin)\n\nCA SHA-256\n\(digest)"
        pendingImport = SiteItem(id: id, name: name, raw: raw, importID: UUID().uuidString, trusted: changed)
        confirmTrust = true
    }

    func approveImport() {
        guard let item = pendingImport, !connected else { cancelImport(); return }
        pendingImport = nil
        sites.removeAll { $0.id == item.id }
        sites.append(item)
        selected = item.id
        message = "站点配置已通过校验并保存"
        persistSites()
    }

    func cancelImport() { pendingImport = nil; message = "已取消导入" }
    private func persistSites() {
        UserDefaults.standard.set(sites.map(\.raw),forKey:"sites")
        UserDefaults.standard.set(Dictionary(uniqueKeysWithValues:sites.map{($0.id,$0.importID)}),forKey:"siteImportIDs")
        UserDefaults.standard.set(sites.filter{$0.trusted}.map(\.id),forKey:"trustedSites")
    }
    private static let connectionErrors = [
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

    func reportDisconnect(_ error: Error) {
        let reason = error.localizedDescription
        message = Self.connectionErrors[reason] ?? reason
    }

    func connect() {
        guard let site = sites.first(where:{$0.id == selected}), !alias.isEmpty, !password.isEmpty else { message = "请选择站点并填写账号密码"; return }
        guard let connectAction else { message = "系统隧道尚未就绪"; return }
        invalidate()
        UserDefaults.standard.set(selected, forKey: "remoteSite")
        let secret = password
        password = ""
        message = "连接中…"
        let replace = replaceSessions
        replaceSessions = false
        connectAction(site, alias, secret, internet, replace)
    }
    func disconnect() {
        invalidate()
        disconnectAction?()
    }
    func refresh() {
        if let phase = systemPhase?() {
            if lastSystemPhase != phase {
                let continuing = lastSystemPhase?.acceptsStatus == true && phase.acceptsStatus
                lastSystemPhase = phase
                if continuing {
                    // Fence replies during path recovery while the viewer keeps its session.
                    epoch &+= 1
                    inventory.cancel()
                    remoteReady = false
                } else { invalidate() }
                connectionSummary = phase.message
                message = connectionSummary
                connected = phase != .offline
            }
            guard phase.acceptsStatus else { return }
        }
        guard let request, refreshEpoch != epoch else { return }
        let version = epoch
        refreshEpoch = version
        DispatchQueue.global(qos:.utility).async { [weak self] in
            do {
                let raw = try request("GET","/desktop/status","")
                let object = try JSONSerialization.jsonObject(with:Data(raw.utf8)) as? [String:Any] ?? [:]
                Task { @MainActor in
                    guard let self, self.finishRefresh(version) else { return }
                    let state = object["state"] as? String ?? "disconnected"
                    let recovering = self.lastSystemPhase == .recovering
                    let connected = recovering || !["disconnected", "failed", "disconnecting"].contains(state)
                    if self.connected != connected { self.connected = connected }
                    if state == "connected", let id = object["site_id"] as? String,
                       let index = self.sites.firstIndex(where: { $0.id == id && $0.trusted }) {
                        self.sites[index].trusted = false
                        self.persistSites()
                    }
                    let active = object["remote_active"] as? Bool == true && object["site_id"] as? String == self.selected
                    let ready = active && !recovering && object["remote_ready"] as? Bool == true
                    if self.remoteReady != ready { self.remoteReady = ready }
                    let traffic = state == "connected" && !recovering ? Self.trafficSummary(object) : ""
                    if self.traffic != traffic { self.traffic = traffic }
                    let code = object["error"] as? String ?? ""
                    let summary = recovering ? SystemTunnelPhase.recovering.message : Self.connectionErrors[code]
                        ?? ["connected":"已连接", "probing":"正在选择入口", "connecting":"正在连接", "negotiating":"正在建立网络路径", "recovering":"正在恢复连接", "authenticating":"正在登录", "disconnecting":"正在断开", "failed":"连接失败，请检查网络与站点配置"][state]
                        ?? (self.connected ? "正在连接" : "未连接")
                    if summary != self.connectionSummary { self.connectionSummary=summary;self.message=summary }
                    let resources = ((object["lease"] as? [String:Any])?["resources"] as? [[String:Any]] ?? [])
                        .map { resource in
                            let name = resource["name"] as? String ?? ""
                            let kind = resource["protocol"] as? String ?? ""
                            if kind == "internet" {
                                return name + (object["internet"] as? Bool == true ? " · 互联网出口已启用" : " · 互联网出口未启用")
                            }
                            return name + " · " + (resource["cidr"] as? String ?? "") + " · " + kind.uppercased()
                        }
                    if self.resources != resources { self.resources = resources }
                    if self.remoteActive && !active {
                        self.clearHosts()
                        self.stopRemote()
                    }
                    self.remoteActive = active
                }
            } catch { Task { @MainActor in
                guard let self, self.finishRefresh(version) else { return }
                self.remoteReady = false
                self.connectionSummary = ""
                self.message = "暂时无法读取连接状态"
            } }
        }
    }
    private func finishRefresh(_ version: UInt64) -> Bool {
        guard refreshEpoch == version else { return false }
        refreshEpoch = nil
        guard version == epoch else { return false }
        if systemPhase?() != lastSystemPhase { refresh(); return false }
        return true
    }
    func loadHosts(more: Bool = false) {
        guard remoteReady, let request, let query = inventory.begin(more: more) else { return }
        let version = epoch, site = selected
        DispatchQueue.global(qos: .utility).async { [weak self] in
            do {
                let page = try RemoteHostPage.load(site: site, after: query.after, request: request)
                Task { @MainActor in
                    guard let self, version == self.epoch, self.inventory.finish(query, page: page) else { return }
                    if self.hosts.isEmpty { self.message = page.after.isEmpty ? "暂无已授权主机" : "本页暂无可观看主机，可继续加载" }
                }
            } catch {
                Task { @MainActor in
                    guard let self, version == self.epoch, self.inventory.finish(query) else { return }
                    self.message = error.localizedDescription
                }
            }
        }
    }
    func view(_ host: HostItem) {
        guard !viewing, host.ready, remoteReady, let request = remoteRequest else { return }
        beginViewing(.site)
        viewer.control = { [site=selected] method,_,body,_,active in
            switch method {
            case "LOCAL_CONTEXT": return try request("GET","/desktop/remote/context?site=" + site,"",active)
            case "LOCAL_SIGN": return try request("POST","/desktop/remote/sign",body,active)
            default: return try request("POST","/desktop/remote/call",body,active)
            }
        }
        viewer.start(site: selected, host: host.id, requestedCapabilities: siteRequest & UInt32(host.capabilities))
        siteRequest = 1
    }
    private func exchangeEvent(_ value:[String:Any],current:Bool) {
        // Completion owns resource cleanup even after stop/site/host changes.
        if value["done"] as? Bool == true {
            if value["action"] as? String == "upload", let url = selectedUpload, value["path"] as? String == url.path {
                finishUpload(url)
            }
            if value["action"] as? String == "download", let path = value["path"] as? String {
                downloads.finish(path: path, succeeded: value["error"] == nil)
            }
        }
        guard current else { return }
        if value["action"] as? String == "video.stats" { videoStats = value["summary"] as? String ?? ""; return }
        if value["action"] as? String == "input" { textInput.receive(value); return }
        if let error=value["error"] as? String { viewerMessage = "操作失败："+error }
        else if remoteCapabilities & 8 != 0, value["action"] as? String == "clipboard.get",let text=value["text"] as? String {
            UIPasteboard.general.string=text
            viewerMessage = "已复制远端剪贴板"
        } else if remoteCapabilities & 32 != 0, let files=value["files"] as? [[String:Any]] { transferFiles=files.compactMap{$0["name"] as? String} }
        else if let bytes=value["bytes"] as? NSNumber,let size=value["size"] as? NSNumber { viewerMessage = "文件传输：\(bytes) / \(size) 字节" }
    }
    func sendClipboard() {
        let text=UIPasteboard.general.string ?? ""
        viewer.command(["action":"clipboard.set","text":text])
    }
    func upload(_ url: URL, for version: UInt64) {
        guard transfers.allowsUpload(version) else { return }
        guard selectedUpload == nil else { viewerMessage = "请等待当前上传完成或取消"; return }
        uploadScoped = url.startAccessingSecurityScopedResource()
        selectedUpload = url
        if !viewer.command(["action":"upload", "path":url.path, "name":url.lastPathComponent]) {
            finishUpload(url)
            viewerMessage = "远程连接不可用或任务队列已满"
        }
    }
    private func finishUpload(_ url: URL) {
        if uploadScoped { url.stopAccessingSecurityScopedResource() }
        uploadScoped = false
        selectedUpload = nil
    }
    func download(_ name: String, for version: UInt64) {
        guard transfers.allowsDownload(version) else { return }
        Task {
            do {
                let url = try await downloads.destination(name)
                guard transfers.allowsDownload(version) else { downloads.finish(path: url.path, succeeded: false); return }
                if !viewer.command(["action":"download","name":name,"path":url.path]) {
                    downloads.finish(path: url.path, succeeded: false)
                    viewerMessage = "远程连接不可用或任务队列已满"
                }
            } catch { if transfers.allowsDownload(version) { viewerMessage = error.localizedDescription } }
        }
    }
    func cancelTransfer() { transfers.cancel(); viewer.command(["action":"cancel"]) }
}
