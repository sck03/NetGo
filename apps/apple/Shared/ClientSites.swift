import Foundation
import CryptoKit
import NetGoApple

extension ClientModel {
    static func validProfile(_ data: Data) -> Bool {
        data.count <= ClientContract.maxProfileBytes && data.withUnsafeBytes { (bytes: UnsafeRawBufferPointer) in
            ng_profile_validate(bytes.bindMemory(to: UInt8.self).baseAddress, bytes.count) == 0
        }
    }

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
        guard Self.validProfile(data), let raw = String(data: data, encoding: .utf8),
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
            changed = previous.requiresImport || !SiteItem.sameAuthority(old, object) || previous.trusted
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
        if selected == item.id {
            alias = ""
            password = ""
            replaceSessions = false
            remember = false
            internet = false
            invalidate()
        }
        sites.removeAll { $0.id == item.id }
        sites.append(item)
        selected = item.id
        message = "站点配置已通过校验并保存"
        persistSites()
    }

    func cancelImport() { pendingImport = nil; message = "已取消导入" }
    func persistSites() {
        UserDefaults.standard.set(sites.map(\.raw),forKey:"sites")
        UserDefaults.standard.set(Dictionary(uniqueKeysWithValues:sites.map{($0.id,$0.importID)}),forKey:"siteImportIDs")
        UserDefaults.standard.set(sites.filter{$0.trusted}.map(\.id),forKey:"trustedSites")
    }

    func connect(restore: Bool = false) {
        guard !connected, !forgetting, let site = sites.first(where: { $0.id == selected }) else { return }
        guard !site.requiresImport else { message = "站点配置不可用，请重新导入"; return }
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
}
