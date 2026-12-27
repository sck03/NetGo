import Foundation
#if os(macOS)
import AppKit
#else
import UIKit
#endif
import SwiftUI
import NetGoApple

struct SiteItem: Identifiable, Equatable {
    let id: String
    let name: String
    let raw: String
    var importID = ""
    var needsImport = false
    var trusted = false

    // Offline imports use the same authority as the Rust profile validator.
    static func originHost(_ value: [String: Any]) -> String? {
        guard let origin = value["Origin"] as? String, origin.hasPrefix("https://"),
              let parts = URLComponents(string: origin), let host = parts.host, !host.isEmpty,
              parts.user == nil, parts.password == nil, (parts.path.isEmpty || parts.path == "/"),
              parts.query == nil, parts.fragment == nil, !origin.hasSuffix(":"),
              (1...65535).contains(parts.port ?? 443) else { return nil }
        return host.lowercased()
    }

    static func sameAuthority(_ old: [String: Any], _ next: [String: Any]) -> Bool {
        guard let host = originHost(old), host == originHost(next) else { return false }
        return old["ID"] as? String == next["ID"] as? String &&
            old["Protocol"] as? Int == next["Protocol"] as? Int &&
            (old["CA"] as? String ?? "") == (next["CA"] as? String ?? "")
    }
}
@MainActor final class ClientModel: ObservableObject {
    let remoteOnly: Bool
    @Published var sites: [SiteItem] = []
    @Published private var inventory = RemoteHostInventory()
    var hosts: [HostItem] { inventory.items }
    var hostsLoading: Bool { inventory.loading }
    var hostsHaveMore: Bool { inventory.hasMore }
    private func clearHosts() { inventory = RemoteHostInventory() }
    @Published var selected = "" { didSet { if selected != oldValue { if oldValue.isEmpty {invalidate()} else {disconnect()} } } }
    @Published var replaceSessions = false
    @Published var resources: [String] = []
    private var epoch: UInt64 = 0
    private var refreshEpoch: UInt64?
    var systemPhase: (() -> SystemTunnelPhase)?
    private var lastSystemPhase: SystemTunnelPhase?
    private var profilesRevision: UInt64?
    private var connectionSummary = ""
    private var remoteActive = false
    private func invalidate() {
        epoch &+= 1
        clearHosts()
        resources = []
        connected = false
        remoteReady = false
        remoteActive = false
        stopRemote()
    }
    private var remoteSuspended=false
    private var nextRemoteAttempt=Date.distantPast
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
#if os(macOS)
        refreshDirectGrants()
#endif
    }
    @Published var directRequest: UInt32 = 1
    private var directViewer = false
    func viewDirect(_ invitation: String) {
        let value = invitation.trimmingCharacters(in: .whitespacesAndNewlines)
        guard directDevice.destination(value) != nil else {
            message = "请粘贴完整直连邀请"; return
        }
        updatePermissions(0)
        directViewer = true
        viewer.control = nil
        viewer.start(site: "", host: value, requestedCapabilities: directRequest, direct: directDevice)
        directRequest = 1
    }
    func stopViewer() {
        directViewer = false
        viewer.stop()
        updatePermissions(0)
    }
    private func stopRemote(suspend: Bool = true) {
        if !directViewer { stopViewer() }
#if os(macOS)
        if !directSharing { stopSharing(suspend: suspend) }
#endif
    }
    @Published var alias = ""
    @Published var password = ""
    @Published var message = "未连接"
    @Published var connected = false
    @Published var remoteReady = false
	@Published var internet = false
	@Published var confirmTrust = false
	private var pendingImport: Data?
    let viewer = RemoteViewer()
    let textInput = RemoteTextInput()
    @Published var transferFiles:[String] = []
    @Published private(set) var videoStats = ""
    @Published var siteRequest: UInt32 = 1
    private var selectedUpload:URL?
    private var uploadScoped = false
    let downloads = RemoteDownloads()
#if os(macOS)
    let host = RemoteHost()
    @Published var hostQuality = UserDefaults.standard.integer(forKey: "remoteQuality") {
        didSet { UserDefaults.standard.set(hostQuality, forKey: "remoteQuality") }
    }
    @Published private(set) var sharing = DesktopSharing()
    @Published private(set) var sharingMessage = "本机共享尚未开启"
    var unattended: Bool { !remoteOnly && sharing.enabled }
    func setUnattended(_ value: Bool) {
        if value && directResume { sharingMessage="请先关闭直连登录恢复，再开启站点无人值守";return }
        if !value {
            if !directSharing { stopSharing() }
            disableUnattendedAction?()
        }
        do {
            try sharing.setEnabled(value)
            if value && !sharing.requested { sharingMessage = "登录启动注册失败，请检查系统登录项" }
        } catch { sharingMessage = "登录启动设置失败：" + error.localizedDescription }
    }
    private var pendingInvitation = ""
    @Published private(set) var directSharing = false
    @Published private(set) var directInvitation = ""
    @Published private(set) var directGrants: [DirectGrantItem] = []
    @Published private(set) var directResume = false
    private var directRecoveryPending = true
    private let directClock = ContinuousClock()
    private var directRecoveryUntil = ContinuousClock().now.advanced(by:.seconds(60))
    private var nextDirectRecovery = ContinuousClock().now
    private func refreshDirectGrants() {
        guard directDevice.policy != nil else {
            if !directGrants.isEmpty {directGrants=[]};if directResume {directResume=false};directRecoveryPending=false;return
        }
        do { try directDevice.expire() }
        catch { directRecoveryPending=false;if directSharing {host.stop()};sharingMessage=error.localizedDescription+"；直连恢复已暂停" }
        guard let state=directDevice.state() else { directGrants=[];directResume=false;return }
        let next=state.devices.map { DirectGrantItem(code:$0.key,grant:$0.value) }.sorted { $0.code<$1.code }
        if next != directGrants {directGrants=next}
        let resume = !state.resume.isEmpty && DirectStartup.requested
        if resume != directResume {directResume=resume}
    }
    func setDirectResume(_ enabled: Bool, address: String, mapping: String) {
        directRecoveryPending=false
        if enabled && unattended { sharingMessage="请先关闭站点无人值守，再开启直连登录恢复";return }
        do { try directDevice.setResume(enabled ? address.trimmingCharacters(in:.whitespacesAndNewlines):"", mapping:enabled ? mapping.trimmingCharacters(in:.whitespacesAndNewlines):"")
            sharingMessage=enabled ? "登录恢复已保存；请在系统设置中允许登录项。授权变更后需重新确认。":"登录恢复已关闭，设备授权保留"
        } catch { sharingMessage=error.localizedDescription }
        refreshDirectGrants()
    }
    func revokeDirect(_ peer: String) {
        stopSharing()
        do { try directDevice.revoke(peer);sharingMessage="所选设备授权已撤销，其他有效授权保留" }
        catch { sharingMessage=error.localizedDescription+"；共享已停止，请重试撤销" }
        refreshDirectGrants()
    }
    private func refreshDirectRecovery() {
        refreshDirectGrants()
        if directSharing && !DirectDesktop.available {
            directRecoveryPending=false;stopSharing(suspend:false);sharingMessage="用户桌面锁屏或会话断开，共享已停止；请手动重新开启"
        }
        guard directRecoveryPending else { return }
        guard directResume, !unattended, let saved=directDevice.state(), !saved.resume.isEmpty else { directRecoveryPending=false;return }
        let now=directClock.now
        if now>=directRecoveryUntil { directRecoveryPending=false;sharingMessage="原 IP 或桌面未在 60 秒内就绪，请手动共享";return }
        guard now>=nextDirectRecovery, DirectStartup.registered, DirectDesktop.available,
              DirectDesktop.addressAvailable(saved.resume), !host.isRunning else { return }
        nextDirectRecovery=now.advanced(by:.seconds(10))
        shareDirect(saved.resume,mapping:saved.mapping)
    }
    func shareDirect(_ ip: String, mapping: String) {
        directRecoveryPending=false
        let address = ip.trimmingCharacters(in: .whitespacesAndNewlines)
        let external = mapping.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let invitation = directDevice.invitation(for: address, mapping: external) else {
            sharingMessage = "请检查本机 IP 和可选的对外地址（数字 IP@端口）"; return
        }
        directSharing = true
        remoteSuspended = true
        pendingInvitation = invitation
        directInvitation = ""
        sharingMessage = "正在开启独立直连共享…"
        host.start(site: "", unattended: false, direct: directDevice, address: address)
    }
    private func clearDirectShare() {
        directSharing = false
        pendingInvitation = ""
        directInvitation = ""
    }
    func stopSharing(suspend: Bool = true) {
        directRecoveryPending=false
        var resumeError = ""
        if suspend && directSharing {
            do { try directDevice.setResume("",mapping:"") }
            catch { resumeError=error.localizedDescription }
            refreshDirectGrants()
        }
        clearDirectShare()
        if suspend { remoteSuspended = true }
        host.stop()
        let text = resumeError.isEmpty ? (suspend ? "本机共享已停止" : "等待网络连接") : "本机共享已停止；"+resumeError
        if sharingMessage != text { sharingMessage = text }
    }
    func shareDesktop() {
        directRecoveryPending=false
        guard remoteReady,let request=remoteRequest else { return };remoteSuspended=false;let site=selected
        clearDirectShare()
        host.start(site:site,unattended:unattended) { method,_,body,_,active in
            if method=="LOCAL_CONTEXT" { return try request("GET","/desktop/remote/context?site="+site,"",active) }
            return try request("POST","/desktop/remote/call",body,active)
        }
    }
#endif
    var request: ((String,String,String) throws -> String)?
    var remoteRequest: RemoteRequest?
    var importAction: ((String,String,Bool) throws -> Void)?
    var connectAction: ((SiteItem,String,String,Bool,Bool) -> Void)?
    var disconnectAction: (() -> Void)?
    var restoreAction: ((String) -> Void)?
    var disableUnattendedAction: (() -> Void)?
    private var timer: Timer?
    private var visible = true
    @Published private(set) var traffic = ""

    private static func trafficSummary(_ status: [String:Any]) -> String {
        guard let data = status["data"] as? [String:Any] else { return "" }
        let candidate = status["control_candidate"] as? String ?? ""
        let entrance = candidate.isEmpty ? "" : "控制入口 \(candidate) · "
        let route = ["direct":"直连", "local_relay":"本地中继", "auxiliary_relay":"VPS 中继", "relay_unknown":"中继（待识别）"][data["path"] as? String ?? ""] ?? "等待连接"
        func kib(_ key: String) -> Int64 { ((data[key] as? NSNumber)?.int64Value ?? 0) / 1024 }
        let freshness = data["stats_stale"] as? Bool == true ? "（上次统计）" : ""
        return "\(entrance)\(route) · 接收 / 发送（KiB）\(freshness)\n网关 \(kib("rx")) / \(kib("tx")) · 全部节点 \(kib("total_rx")) / \(kib("total_tx"))"
    }

    func setVisible(_ value: Bool) {
#if os(macOS)
        if value { refreshSharing() }
#endif
        visible = value
        timer?.invalidate()
        timer = Timer.scheduledTimer(withTimeInterval: value ? 2 : 15, repeats: true) { [weak self] _ in
            Task { @MainActor in self?.refreshIfNeeded() }
        }
        if value { refresh() }
    }

    private func refreshIfNeeded() {
        var backgroundNeeded = connected || remoteCapabilities != 0
#if os(macOS)
        refreshDirectRecovery()
        if sharing.requested { refreshSharing() }
        backgroundNeeded = backgroundNeeded || unattended || host.isRunning
#endif
        if visible || backgroundNeeded { refresh() }
    }

#if os(macOS)
    private func refreshSharing() {
        var updated = sharing
        updated.refresh()
        guard updated.registration != sharing.registration else { return }
        if unattended && !updated.enabled && !directSharing { stopSharing() }
        sharing = updated
    }
#endif

    init(remoteOnly: Bool = false) {
        self.remoteOnly=remoteOnly
        sites = (UserDefaults.standard.stringArray(forKey:"sites") ?? []).compactMap { raw in guard let object = try? JSONSerialization.jsonObject(with:Data(raw.utf8)) as? [String:Any], let id = object["ID"] as? String else { return nil }; return SiteItem(id:id,name:object["Name"] as? String ?? id,raw:raw,importID:(UserDefaults.standard.dictionary(forKey:"siteImportIDs")?[id] as? String) ?? "",needsImport:UserDefaults.standard.stringArray(forKey:"pendingSites")?.contains(id) ?? false,trusted:UserDefaults.standard.stringArray(forKey:"trustedSites")?.contains(id) ?? false) }
        if remoteOnly {sites=[]}
        selected = remoteOnly ? "" : UserDefaults.standard.string(forKey:"remoteSite") ?? sites.first?.id ?? ""
        viewer.ended = { [weak self] in self?.directViewer = false }
        viewer.changed = { [weak self] text in self?.message = text }
        textInput.changed = { [weak self] text in self?.message = text }
        viewer.event = { [weak self] value,current in self?.exchangeEvent(value,current:current) }
        viewer.permissionsChanged = { [weak self] bits in self?.updatePermissions(bits) }
#if os(macOS)
        host.changed = { [weak self] event in
            switch event {
            case .listening:
                if let self, self.directSharing { self.directInvitation = self.pendingInvitation }
            case .stopped:
                self?.clearDirectShare()
            case .permissionRequired:
                self?.clearDirectShare()
                self?.remoteSuspended = true
                self?.sharingMessage = "请在系统设置中允许 NetGo 屏幕录制，再重新开启共享"
            case .message(let text): self?.sharingMessage = text
            case .trustedChanged: self?.refreshDirectGrants()
            }
        }
#endif
        setVisible(true)
#if os(macOS)
        refreshDirectRecovery()
#endif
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
                while let chunk = try file.read(upToCount: min(8192, 65537 - data.count)), !chunk.isEmpty {
                    data.append(chunk)
                    guard data.count <= 65536 else {
                        throw NSError(domain: "NetGo", code: 1, userInfo: [NSLocalizedDescriptionKey: "站点文件不能超过 64 KiB"])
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
    func importSite(_ data: Data, approved: Bool = false) {
        do {
            guard data.count <= 65536, let object = try JSONSerialization.jsonObject(with:data) as? [String:Any], let id = object["ID"] as? String, let name = object["Name"] as? String, object["Protocol"] as? Int == 3 else { throw NSError(domain:"NetGo",code:1,userInfo:[NSLocalizedDescriptionKey:"请选择有效的站点配置文件"]) }
            let raw = String(decoding:data,as:UTF8.self)
            guard SiteItem.originHost(object) != nil else {
                throw NSError(domain:"NetGo",code:1,userInfo:[NSLocalizedDescriptionKey:"站点地址无效"])
            }
            let previous = sites.first(where:{$0.id == id})?.raw ?? ""
            if let old = try? JSONSerialization.jsonObject(with:Data(previous.utf8)) as? [String:Any] {
                let oldRevision = old["ConfigRevision"] as? UInt64 ?? 0
                let revision = object["ConfigRevision"] as? UInt64 ?? 0
                let changed = !SiteItem.sameAuthority(old, object)
                guard revision >= oldRevision, !changed || revision > oldRevision else { throw NSError(domain:"NetGo",code:1,userInfo:[NSLocalizedDescriptionKey:"配置版本过旧，请重新从服务器导出"]) }
                if changed && !approved {
                    pendingImport = data
                    confirmTrust = true
                    return
                }
                if oldRevision > 0 && revision == oldRevision {
                    var a = old, b = object; a.removeValue(forKey:"Name"); b.removeValue(forKey:"Name")
                    guard NSDictionary(dictionary:a).isEqual(to:b) else { throw NSError(domain:"NetGo",code:1,userInfo:[NSLocalizedDescriptionKey:"同一版本的配置内容不一致"]) }
                }
            }
            let item = SiteItem(id:id,name:name,raw:raw,importID:UUID().uuidString,needsImport:importAction == nil,trusted:approved)
            if let action = importAction {
                message = "导入中…"
                DispatchQueue.global().async { [weak self] in
                    do { try action(previous,raw,approved); Task { @MainActor in self?.saveSite(item,message:"站点已导入") } }
                    catch { Task { @MainActor in self?.message = error.localizedDescription } }
                }
            } else { saveSite(item,message:"站点已保存，连接时验证") }
        } catch { message = error.localizedDescription }
    }
    private func saveSite(_ item: SiteItem,message: String) {
        profilesRevision = nil
        sites.removeAll { $0.id == item.id }; sites.append(item); selected = item.id; self.message = message
        persistSites()
    }
    private func persistSites() {
        UserDefaults.standard.set(sites.map(\.raw),forKey:"sites")
        UserDefaults.standard.set(Dictionary(uniqueKeysWithValues:sites.filter{$0.needsImport}.map{($0.id,$0.importID)}),forKey:"siteImportIDs")
        UserDefaults.standard.set(sites.filter{$0.needsImport}.map(\.id),forKey:"pendingSites")
        UserDefaults.standard.set(sites.filter{$0.trusted}.map(\.id),forKey:"trustedSites")
    }
    private func synchronizeProfiles(_ data: Data) -> Bool {
        guard let values = try? JSONSerialization.jsonObject(with:data) as? [[String:Any]] else { return false }
        var updated = sites
        for value in values {
            guard let id=value["ID"] as? String, let bytes=try? JSONSerialization.data(withJSONObject:value,options:.sortedKeys) else {continue}
            if let pending=sites.first(where:{$0.id==id && $0.needsImport}), let old=try? JSONSerialization.jsonObject(with:Data(pending.raw.utf8)) as? [String:Any] {
                let pendingRevision = old["ConfigRevision"] as? UInt64 ?? 0
                let revision = value["ConfigRevision"] as? UInt64 ?? 0
                guard SiteItem.sameAuthority(old, value), revision >= pendingRevision else { continue }
                // A status refresh at the old endpoint cannot acknowledge a pending import.
                if revision == pendingRevision && old["Origin"] as? String != value["Origin"] as? String { continue }
            }
            let item = SiteItem(id:id,name:value["Name"] as? String ?? id,raw:String(decoding:bytes,as:UTF8.self))
            if let index=updated.firstIndex(where:{$0.id==id}) { updated[index]=item } else { updated.append(item) }
        }
        if updated != sites { sites=updated; persistSites() }
        return true
    }
    func approveImport() { if let data = pendingImport { pendingImport = nil; importSite(data,approved:true) } }
    func cancelImport() { pendingImport = nil }
    func connect() {
        guard let site = sites.first(where:{$0.id == selected}), !alias.isEmpty, !password.isEmpty else { message = "请选择站点并填写账号密码"; return }
        invalidate();remoteSuspended=false
        UserDefaults.standard.set(selected,forKey:"remoteSite")
        let secret = password; password = ""; message = "连接中…"
        if let connectAction = connectAction { connectAction(site,alias,secret,internet,replaceSessions); return }
        let body = encode(["Site":site.id,"Alias":alias,"Password":secret,"Replace":replaceSessions,"Internet":internet])
        operation("POST","/desktop/connect",body)
    }
    func disconnect() { invalidate(); connected=false; if let disconnectAction = disconnectAction { disconnectAction() } else { operation("POST","/desktop/disconnect","{}") } }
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
                if phase == .offline { profilesRevision = nil }
            }
            guard phase.acceptsStatus else { return }
        }
        guard let request, refreshEpoch != epoch else { return }
        let version = epoch, knownProfiles = profilesRevision
        refreshEpoch = version
        DispatchQueue.global(qos:.utility).async { [weak self] in
            do {
                let raw = try request("GET","/desktop/status","")
                let object = try JSONSerialization.jsonObject(with:Data(raw.utf8)) as? [String:Any] ?? [:]
                let revision = object["profiles_revision"] as? UInt64 ?? 0
                let profiles: String?
                if knownProfiles == revision { profiles=nil } else { profiles=try? request("GET","/desktop/profiles","") }
                Task { @MainActor in
                    guard let self, self.finishRefresh(version) else { return }
                    let state = object["state"] as? String ?? "disconnected"
                    let recovering = self.lastSystemPhase == .recovering
                    let connected = recovering || !["disconnected", "failed", "disconnecting"].contains(state)
                    if self.connected != connected { self.connected = connected }
                    let active = object["remote_active"] as? Bool == true && object["site_id"] as? String == self.selected
                    let ready = active && !recovering && object["remote_ready"] as? Bool == true
                    if self.remoteReady != ready { self.remoteReady = ready }
                    let traffic = state == "connected" && !recovering ? Self.trafficSummary(object) : ""
                    if self.traffic != traffic { self.traffic = traffic }
                    let summary = recovering ? SystemTunnelPhase.recovering.message : (object["error"] as? String).flatMap { $0.isEmpty ? nil : $0 }
                        ?? ["connected":"已连接", "negotiating":"正在建立网络路径", "recovering":"正在恢复连接", "authenticating":"正在登录", "disconnecting":"正在断开"][state]
                        ?? (self.connected ? "正在连接" : "未连接")
                    if summary != self.connectionSummary { self.connectionSummary=summary;self.message=summary }
                    let resources = ((object["lease"] as? [String:Any])?["resources"] as? [[String:Any]] ?? [])
                        .map { ($0["name"] as? String ?? "") + " · " + ($0["cidr"] as? String ?? "") }
                    if self.resources != resources { self.resources = resources }
                    if self.remoteActive && !active {
                        self.clearHosts()
                        self.stopRemote(suspend: false)
                    }
                    self.remoteActive = active
#if os(macOS)
                    if self.unattended && !self.directSharing && !self.remoteSuspended && Date()>=self.nextRemoteAttempt {
                        if self.remoteReady,object["site_id"] as? String == self.selected,!self.host.isRunning {
                            self.nextRemoteAttempt=Date().addingTimeInterval(30);self.shareDesktop()
                        } else if !self.selected.isEmpty, !self.connected, ["failed","disconnected"].contains(state) {
                            self.nextRemoteAttempt=Date().addingTimeInterval(30)
                            self.restoreAction?(self.selected)
                        }
                    }
#endif
                    if let profiles=profiles,self.synchronizeProfiles(Data(profiles.utf8)) {self.profilesRevision=revision}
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
        guard host.ready, remoteReady, let request = remoteRequest else { return }
        directViewer = false
        viewer.control = { [site=selected] method,_,body,_,active in
            switch method {
            case "LOCAL_CONTEXT": return try request("GET","/desktop/remote/context?site=" + site,"",active)
            case "LOCAL_SIGN": return try request("POST","/desktop/remote/sign",body,active)
            default: return try request("POST","/desktop/remote/call",body,active)
            }
        }
        updatePermissions(0)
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
        if let error=value["error"] as? String { message="操作失败："+error }
        else if remoteCapabilities & 8 != 0, value["action"] as? String == "clipboard.get",let text=value["text"] as? String {
#if os(macOS)
            NSPasteboard.general.clearContents();NSPasteboard.general.setString(text,forType:.string)
#else
            UIPasteboard.general.string=text
#endif
            message="已复制远端剪贴板"
        } else if remoteCapabilities & 32 != 0, let files=value["files"] as? [[String:Any]] { transferFiles=files.compactMap{$0["name"] as? String} }
        else if let bytes=value["bytes"] as? NSNumber,let size=value["size"] as? NSNumber { message="文件传输：\(bytes) / \(size) 字节" }
    }
    func sendClipboard() {
#if os(macOS)
        let text=NSPasteboard.general.string(forType:.string) ?? ""
#else
        let text=UIPasteboard.general.string ?? ""
#endif
        viewer.command(["action":"clipboard.set","text":text])
    }
    func upload(_ url: URL, for version: UInt64) {
        guard transfers.allowsUpload(version) else { return }
        guard selectedUpload == nil else { message = "请等待当前上传完成或取消"; return }
        uploadScoped = url.startAccessingSecurityScopedResource()
        selectedUpload = url
        if !viewer.command(["action":"upload", "path":url.path, "name":url.lastPathComponent]) {
            finishUpload(url)
            message = "远程连接不可用或任务队列已满"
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
                    message = "远程连接不可用或任务队列已满"
                }
            } catch { if transfers.allowsDownload(version) { message=error.localizedDescription } }
        }
    }
    func cancelTransfer() { transfers.cancel(); viewer.command(["action":"cancel"]) }
    private func operation(_ method: String,_ path: String,_ body: String) {
        let version=epoch
        guard let request = request else { return }
        DispatchQueue.global().async { [weak self] in
            do { _ = try request(method,path,body); Task { @MainActor in if self?.epoch==version {self?.refresh()} } }
            catch { Task { @MainActor in if self?.epoch==version {self?.message = error.localizedDescription} } }
        }
    }
    private func encode(_ object: [String:Any]) -> String { String(decoding:(try? JSONSerialization.data(withJSONObject:object)) ?? Data(),as:UTF8.self) }
}
