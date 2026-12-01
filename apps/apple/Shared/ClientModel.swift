import Foundation
#if os(macOS)
import AppKit
import ServiceManagement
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
}
@MainActor final class ClientModel: ObservableObject {
    @Published var sites: [SiteItem] = []
    @Published var hosts: [HostItem] = []
    @Published var hostsLoading = false
    @Published var hostsHaveMore = false
    private var hostAfter = ""
    private func clearHosts() { hostEpoch &+= 1; hosts = []; hostAfter = ""; hostsHaveMore = false; hostsLoading = false }
    @Published var selected = "" { didSet { if selected != oldValue { if oldValue.isEmpty {invalidate()} else {disconnect()} } } }
    @Published var replaceSessions = false
    @Published var resources: [String] = []
    private var epoch: UInt64 = 0
    private var hostEpoch: UInt64 = 0
    private var refreshing = false
    private var profilesRevision: UInt64?
    private var connectionSummary = ""
    private func invalidate() { epoch &+= 1; clearHosts(); resources=[]; connected=false; remoteReady=false; stopRemote() }
    private var remoteSuspended=false
    private var nextRemoteAttempt=Date.distantPast
    private var transferEpoch: UInt64 = 0
    private func clearRemotePresentation() { transferEpoch &+= 1;transferFiles=[];remoteCapabilities=0;textInput.reset() }
    func stopRemote(suspend:Bool=true) { if suspend {remoteSuspended=true};viewer.stop();clearRemotePresentation()
#if os(macOS)
        host.stop()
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
    @Published var remoteCapabilities: UInt32 = 0
    @Published var remoteViewOnly = false
    @Published var remoteAudio = true
    private var selectedUpload:URL?
    let downloads = RemoteDownloads()
    private var preparingDownload = false
    private var pendingDownload:URL?
#if os(macOS)
    let host = RemoteHost()
    @Published var unattended=UserDefaults.standard.bool(forKey:"remoteUnattended") { didSet {
        UserDefaults.standard.set(unattended,forKey:"remoteUnattended")
        do {if unattended {try SMAppService.mainApp.register()} else {try SMAppService.mainApp.unregister()}} catch {message="登录启动设置："+error.localizedDescription}
        if !unattended {stopRemote();disableUnattendedAction?()}
    }}
    func shareDesktop() {
        guard remoteReady,let request=remoteRequest else { return };remoteSuspended=false;viewer.stop();clearRemotePresentation();let site=selected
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
    var restoreAction: (() -> Void)?
    var disableUnattendedAction: (() -> Void)?
    private var timer: Timer?
    private var visible = true

    func setVisible(_ value: Bool) {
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
        backgroundNeeded = backgroundNeeded || unattended || host.isRunning
#endif
        if visible || backgroundNeeded { refresh() }
    }

    init() {
        sites = (UserDefaults.standard.stringArray(forKey:"sites") ?? []).compactMap { raw in guard let object = try? JSONSerialization.jsonObject(with:Data(raw.utf8)) as? [String:Any], let id = object["ID"] as? String else { return nil }; return SiteItem(id:id,name:object["Name"] as? String ?? id,raw:raw,importID:(UserDefaults.standard.dictionary(forKey:"siteImportIDs")?[id] as? String) ?? "",needsImport:UserDefaults.standard.stringArray(forKey:"pendingSites")?.contains(id) ?? false,trusted:UserDefaults.standard.stringArray(forKey:"trustedSites")?.contains(id) ?? false) }
        selected = UserDefaults.standard.string(forKey:"remoteSite") ?? sites.first?.id ?? ""
        viewer.changed = { [weak self] text in self?.message = text }
        textInput.changed = { [weak self] text in self?.message = text }
        viewer.event = { [weak self] value,current in self?.exchangeEvent(value,current:current) }
        viewer.permissionsChanged = { [weak self] bits in
            self?.remoteCapabilities=bits
            if bits == 0 { self?.transferFiles=[]; self?.textInput.reset() }
        }
#if os(macOS)
        host.changed = { [weak self] text in Task { @MainActor in self?.message=text;if text.contains("系统设置") {self?.remoteSuspended=true} } }
#endif
        setVisible(true)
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
            guard data.count <= 65536, let object = try JSONSerialization.jsonObject(with:data) as? [String:Any], let id = object["ID"] as? String, let name = object["Name"] as? String, object["Protocol"] as? Int == 2 else { throw NSError(domain:"NetGo",code:1,userInfo:[NSLocalizedDescriptionKey:"请选择有效的站点配置文件"]) }
            let raw = String(decoding:data,as:UTF8.self)
            if !approved, let previous = sites.first(where:{$0.id == id}), let old = try? JSONSerialization.jsonObject(with:Data(previous.raw.utf8)) as? [String:Any], (old["Origin"] as? String != object["Origin"] as? String || old["CA"] as? String != object["CA"] as? String) { pendingImport = data; confirmTrust = true; return }
            let previous = sites.first(where:{$0.id == id})?.raw ?? ""
            if let old = try? JSONSerialization.jsonObject(with:Data(previous.utf8)) as? [String:Any] {
                let oldRevision = old["ConfigRevision"] as? UInt64 ?? 0
                let revision = object["ConfigRevision"] as? UInt64 ?? 0
                guard revision >= oldRevision, !approved || revision > oldRevision else { throw NSError(domain:"NetGo",code:1,userInfo:[NSLocalizedDescriptionKey:"配置版本过旧，请重新从服务器导出"]) }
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
                if old["Origin"] as? String != value["Origin"] as? String || old["CA"] as? String != value["CA"] as? String || (old["ConfigRevision"] as? UInt64 ?? 0) > (value["ConfigRevision"] as? UInt64 ?? 0) {continue}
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
        guard let request = request, !refreshing else { return }
        refreshing=true; let version=epoch; let knownProfiles=profilesRevision
        DispatchQueue.global(qos:.utility).async { [weak self] in
            do {
                let raw = try request("GET","/desktop/status","")
                let object = try JSONSerialization.jsonObject(with:Data(raw.utf8)) as? [String:Any] ?? [:]
                let revision = object["profiles_revision"] as? UInt64 ?? 0
                let profiles: String?
                if knownProfiles == revision { profiles=nil } else { profiles=try? request("GET","/desktop/profiles","") }
                Task { @MainActor in
                    guard let self=self else{return}; self.refreshing=false; guard version==self.epoch else{return}
                    let state = object["state"] as? String ?? "disconnected"
                    self.connected = !["disconnected", "failed", "disconnecting"].contains(state)
                    self.remoteReady=object["remote_ready"] as? Bool == true
                    let summary = (object["error"] as? String).flatMap { $0.isEmpty ? nil : $0 }
                        ?? ["connected":"已连接", "negotiating":"正在建立网络路径", "recovering":"正在恢复连接", "authenticating":"正在登录", "disconnecting":"正在断开"][state]
                        ?? (self.connected ? "正在连接" : "未连接")
                    if summary != self.connectionSummary { self.connectionSummary=summary;self.message=summary }
                    self.resources=((object["lease"] as? [String:Any])?["resources"] as? [[String:Any]] ?? []).map{($0["name"] as? String ?? "") + " · " + ($0["cidr"] as? String ?? "")}
                    if object["remote_active"] as? Bool != true { self.clearHosts(); self.resources=[]; self.stopRemote(suspend:false) }
#if os(macOS)
                    if self.unattended && !self.remoteSuspended && Date()>=self.nextRemoteAttempt {
                        if self.remoteReady,object["site_id"] as? String == self.selected,!self.host.isRunning {
                            self.nextRemoteAttempt=Date().addingTimeInterval(30);self.shareDesktop()
                        } else if !self.connected,["failed","disconnected"].contains(object["state"] as? String ?? "") {
                            self.nextRemoteAttempt=Date().addingTimeInterval(30)
                            self.restoreAction?()
                        }
                    }
#endif
                    if let profiles=profiles,self.synchronizeProfiles(Data(profiles.utf8)) {self.profilesRevision=revision}
                }
            } catch { Task { @MainActor in
                guard let self=self else{return}; self.refreshing=false
                if version==self.epoch { self.remoteReady=false; self.message="暂时无法读取连接状态" }
            } }
        }
    }
    func loadHosts(more: Bool = false) {
        guard remoteReady, let request = request, !hostsLoading, !more || hostsHaveMore else { return }
        hostEpoch &+= 1
        let version = epoch, query = hostEpoch, site = selected, after = more ? hostAfter : ""
        hostsLoading = true
        DispatchQueue.global(qos: .utility).async { [weak self] in
            do {
                let page = try RemoteHostPage.load(site: site, after: after, request: request)
                Task { @MainActor in
                    guard let self = self, version == self.epoch, query == self.hostEpoch else { return }
                    let previous = more ? self.hosts : []
                    let known = Set(previous.map { $0.id })
                    self.hosts = previous + page.items.filter { !known.contains($0.id) }
                    self.hostAfter = page.after
                    self.hostsHaveMore = !page.after.isEmpty
                    self.hostsLoading = false
                    if self.hosts.isEmpty { self.message = page.after.isEmpty ? "暂无已授权主机" : "本页暂无可观看主机，可继续加载" }
                }
            } catch {
                Task { @MainActor in
                    guard let self = self, version == self.epoch, query == self.hostEpoch else { return }
                    self.hostsLoading = false
                    self.message = error.localizedDescription
                }
            }
        }
    }
    func view(_ host: HostItem) {
        guard host.ready, remoteReady, let request = remoteRequest else { return }
        remoteSuspended=true
#if os(macOS)
        self.host.stop()
#endif
        viewer.control = { [site=selected] method,_,body,_,active in
            switch method {
            case "LOCAL_CONTEXT": return try request("GET","/desktop/remote/context?site=" + site,"",active)
            case "LOCAL_SIGN": return try request("POST","/desktop/remote/sign",body,active)
            default: return try request("POST","/desktop/remote/call",body,active)
            }
        }
        clearRemotePresentation()
        viewer.start(site:selected,host:host.id,audio:remoteAudio,viewOnly:remoteViewOnly)
    }
    private func exchangeEvent(_ value:[String:Any],current:Bool) {
        // Completion owns resource cleanup even after stop/site/host changes.
        if value["done"] as? Bool == true {
            if value["action"] as? String == "upload",value["path"] as? String == selectedUpload?.path {
                selectedUpload?.stopAccessingSecurityScopedResource();selectedUpload=nil
            }
            if value["action"] as? String == "download", let path=value["path"] as? String, path==pendingDownload?.path {
                if current && value["error"]==nil { downloads.refresh() }
                else if let url=pendingDownload { downloads.discard(url) }
                pendingDownload=nil
            }
        }
        guard current else { return }
        if value["action"] as? String == "input" { textInput.receive(value); return }
        if let error=value["error"] as? String { message="操作失败："+error }
        else if value["action"] as? String == "clipboard.get",let text=value["text"] as? String {
#if os(macOS)
            NSPasteboard.general.clearContents();NSPasteboard.general.setString(text,forType:.string)
#else
            UIPasteboard.general.string=text
#endif
            message="已复制远端剪贴板"
        } else if let files=value["files"] as? [[String:Any]] { transferFiles=files.compactMap{$0["name"] as? String} }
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
    func upload(_ url:URL) { guard selectedUpload==nil else { message="请等待当前上传完成或取消";return };_ = url.startAccessingSecurityScopedResource();selectedUpload=url;if !viewer.command(["action":"upload","path":url.path,"name":url.lastPathComponent]) { url.stopAccessingSecurityScopedResource();selectedUpload=nil;message="远程连接不可用或任务队列已满" } }
    func download(_ name:String) {
        guard pendingDownload==nil && !preparingDownload else { message="请等待当前下载完成或取消";return }
        preparingDownload = true
        let version = transferEpoch
        Task {
            defer { preparingDownload = false }
            do {
                let url = try await downloads.destination(name)
                guard transferEpoch == version, remoteCapabilities & 32 != 0 else { downloads.discard(url); return }
                if viewer.command(["action":"download","name":name,"path":url.path]) { pendingDownload=url }
                else { downloads.discard(url);message="远程连接不可用或任务队列已满" }
            } catch { if transferEpoch == version { message=error.localizedDescription } }
        }
    }
    func cancelTransfer() { transferEpoch &+= 1; _ = viewer.command(["action":"cancel"]) }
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
