import Foundation
import CryptoKit
import UIKit
import SwiftUI
import NetGoApple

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
            siteRequest = ClientContract.view
            replaceSessions = false
            remember = false
            internet = false
            alias = ""
            password = ""
            if oldValue.isEmpty { invalidate() } else { disconnect() }
        }
    }
    @Published var remember = false
    @Published private(set) var forgetting = false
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
        traffic = nil
        controlEntrance = ""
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
        if bits & ClientContract.download == 0 { queue.clearFiles() }
        if bits == 0 { videoStats = "" }
        if bits & ClientContract.input == 0 { textInput.interrupt() }
    }
    @Published private(set) var directDevice = DirectDevice()
    func retryDirectIdentity() {
        if directDevice.policy == nil { directDevice=DirectDevice() }
    }
    @Published var directRequest = ClientContract.view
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
        queue.begin(viewer.start(site: "", host: value, requestedCapabilities: directRequest, direct: directDevice))
        directRequest = ClientContract.view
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
    let queue = TransferQueue()
    @Published private(set) var videoStats = ""
    @Published var siteRequest = ClientContract.view
    var request: ((String,String,String) throws -> String)?
    var remoteRequest: RemoteRequest?
    var connectAction: ((SiteLogin) -> Void)?
    var disconnectAction: (() -> Void)?
    private var timer: Timer?
    @Published private(set) var traffic: SiteSnapshot.Traffic?
    @Published private(set) var controlEntrance = ""

    func setVisible(_ value: Bool) {
        timer?.invalidate()
        timer = nil
        guard value else {
            viewer.input(["type": "release"])
            textInput.interrupt()
            return
        }
        timer = Timer.scheduledTimer(withTimeInterval: 2, repeats: true) { [weak self] _ in
            Task { @MainActor in self?.refresh() }
        }
        refresh()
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
        viewer.event = { [weak self] value, session, current in
            self?.exchangeEvent(value, session: session, current: current)
        }
        viewer.drained = { [weak self] session in self?.queue.drain(session) }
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
                while let chunk = try file.read(upToCount: min(8192, ClientContract.maxProfileBytes + 1 - data.count)), !chunk.isEmpty {
                    data.append(chunk)
                    guard data.count <= ClientContract.maxProfileBytes else {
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
        guard data.count <= ClientContract.maxProfileBytes else { message = "站点配置不能超过 1 MiB"; return }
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
    func reportDisconnect(_ error: Error) {
        let reason = error.localizedDescription
        message = SiteSnapshot.errors[reason] ?? reason
    }

    func connect(restore: Bool = false) {
        guard !connected, !forgetting, let site = sites.first(where: { $0.id == selected }) else { return }
        guard restore || (!alias.isEmpty && !password.isEmpty) else { message = "请填写账号和密码"; return }
        guard let connectAction else { message = "系统隧道尚未就绪"; return }
        let login = SiteLogin(site: site, alias: restore ? "" : alias, password: restore ? "" : password,
                              internet: internet, replace: replaceSessions, remember: remember, restore: restore)
        invalidate()
        UserDefaults.standard.set(selected, forKey: "remoteSite")
        password = ""
        replaceSessions = false
        remember = false
        message = "连接中…"
        connectAction(login)
    }

    func forgetLogin() {
        guard !connected, !forgetting, !selected.isEmpty, systemPhase?() == .offline else { return }
        let id = selected, version = epoch
        forgetting = true
        Task {
            let success = await Task.detached(priority: .userInitiated) { SiteLogin.forget(id) }.value
            forgetting = false
            guard id == selected, version == epoch, !connected else { return }
            if success { remember = false; alias = ""; password = "" }
            message = success ? "已清除本站保存的登录信息" : "无法清除登录信息，请稍后重试"
        }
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
                let snapshot = try JSONDecoder().decode(SiteSnapshot.self, from: Data(raw.utf8))
                Task { @MainActor in
                    guard let self, self.finishRefresh(version) else { return }
                    self.apply(snapshot)
                }
            } catch { Task { @MainActor in
                guard let self, self.finishRefresh(version) else { return }
                self.remoteReady = false
                self.traffic = nil
                self.controlEntrance = ""
                self.connectionSummary = ""
                self.message = "暂时无法读取连接状态"
            } }
        }
    }
    private func apply(_ status: SiteSnapshot) {
        let recovering = lastSystemPhase == .recovering
        let sameSite = status.site_id == selected
        let active = sameSite && ClientContract.activeStates.contains(status.state) && status.remote_active
        let usable = sameSite && ClientContract.readyStates.contains(status.state) && !recovering
        let ready = usable && active && status.remote_ready
        if usable, let index = sites.firstIndex(where: { $0.id == selected && $0.trusted }) {
            sites[index].trusted = false
            persistSites()
        }
        if remoteReady != ready { remoteReady = ready }
        let current = active && !recovering ? status.data : nil
        if traffic != current { traffic = current }
        let entrance = sameSite ? status.control_candidate : ""
        if controlEntrance != entrance { controlEntrance = entrance }
        let summary = recovering ? SystemTunnelPhase.recovering.message : status.label
        if summary != connectionSummary { connectionSummary = summary; message = summary }
        let available = sameSite ? status.resources : []
        if resources != available { resources = available }
        if remoteActive && !active {
            clearHosts()
            stopRemote()
        }
        remoteActive = active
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
        queue.begin(viewer.start(site: selected, host: host.id, requestedCapabilities: siteRequest & UInt32(host.capabilities)))
        siteRequest = ClientContract.view
    }
    private func exchangeEvent(_ value: [String: Any], session: UInt64, current: Bool) {
        let action = value["action"] as? String
        if action == "upload" || action == "download" {
            queue.receive(value, for: session)
            return
        }
        guard current else { return }
        if action == "video.stats" { videoStats = value["summary"] as? String ?? ""; return }
        if action == "input" { textInput.receive(value); return }
        if let error = value["error"] as? String {
            viewerMessage = remoteAccessMessage(error)
        } else if remoteCapabilities & ClientContract.clipboard != 0, action == "clipboard.get",
                  let text = value["text"] as? String {
            UIPasteboard.general.string = text
            viewerMessage = "已复制远端剪贴板"
        } else if remoteCapabilities & ClientContract.download != 0, action == "file.list" {
            queue.page(value)
        }
    }

    func sendClipboard() {
        guard remoteCapabilities & ClientContract.clipboard != 0 else { return }
        viewer.command(["action": "clipboard.set", "text": UIPasteboard.general.string ?? ""])
    }

    func upload(_ url: URL, for version: UInt64) {
        guard transfers.allowsUpload(version) else { return }
        guard queue.reserveUpload(url) else { viewerMessage = "请等待当前上传完成或取消"; return }
        if !viewer.command(["action": "upload", "path": url.path, "name": url.lastPathComponent]) {
            queue.releaseUpload()
        }
    }

    func download(_ name: String, for version: UInt64) {
        guard transfers.allowsDownload(version) else { return }
        Task {
            do {
                let url = try await queue.downloads.destination(name)
                guard transfers.allowsDownload(version),
                      viewer.command(["action": "download", "name": name, "path": url.path]) else {
                    queue.downloads.finish(path: url.path, succeeded: false)
                    return
                }
                queue.reserveDownload(url)
            } catch { if transfers.allowsDownload(version) { viewerMessage = error.localizedDescription } }
        }
    }

    func cancelTransfer(id: UInt64? = nil) {
        if let id { viewer.command(["action": "cancel", "transfer_id": id]) }
        else { transfers.cancel(); viewer.command(["action": "cancel"]) }
    }
}
