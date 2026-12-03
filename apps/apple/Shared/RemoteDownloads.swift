import Foundation
import Combine

struct RemoteDownload: Identifiable, Sendable {
    let url: URL
    let bytes: Int64
    let date: Date
    var id: URL { url }
}

// One actor owns recovery, quota accounting and disk mutations. UI refreshes cannot
// race a transfer commit or remove a folder that is still being written.
private actor DownloadStorage {
    let root: URL
    private var recovered = false
    private let fileLimit: Int64 = 1 << 30 // Shared remote file protocol limit.
    private let libraryLimit: Int64 = 4 << 30
    init(root: URL) { self.root = root.standardizedFileURL }

    private func folders() throws -> [URL] {
        let fm = FileManager.default
        guard fm.fileExists(atPath: root.path) else { return [] }
        guard try root.resourceValues(forKeys: [.isSymbolicLinkKey]).isSymbolicLink != true else {
            throw CocoaError(.fileReadNoPermission)
        }
        return try fm.contentsOfDirectory(at: root, includingPropertiesForKeys: [.isDirectoryKey, .isSymbolicLinkKey])
            .filter { url in
                let kind = try url.resourceValues(forKeys: [.isDirectoryKey, .isSymbolicLinkKey])
                return UUID(uuidString: url.lastPathComponent) != nil && kind.isDirectory == true && kind.isSymbolicLink != true
            }
    }
    private func recover() throws {
        guard !recovered else { return }
        let fm = FileManager.default
        for folder in try folders() {
            let children = try fm.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)
            if children.contains(where: { $0.lastPathComponent == ".pending" }) {
                try fm.removeItem(at: folder)
                continue
            }
            // Also reclaim pre-marker crash artifacts without deleting completed files.
            for file in children where Self.isPartial(file.lastPathComponent) {
                try fm.removeItem(at: file)
            }
            if try fm.contentsOfDirectory(atPath: folder.path).isEmpty { try fm.removeItem(at: folder) }
        }
        recovered = true
    }
    private static func isPartial(_ name: String) -> Bool {
        guard name.hasPrefix(".netgo-"), name.hasSuffix(".part"), name.utf8.count == 34 else { return false }
        return name.dropFirst(7).dropLast(5).utf8.allSatisfy {
            (65...90).contains($0) || (97...122).contains($0) || (48...57).contains($0) || $0 == 45 || $0 == 95
        }
    }
    func scan() throws -> [RemoteDownload] {
        try recover()
        var files: [RemoteDownload] = []
        for folder in try folders() {
            if FileManager.default.fileExists(atPath: folder.appendingPathComponent(".pending").path) { continue }
            for file in try FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: [.isRegularFileKey, .isSymbolicLinkKey, .fileSizeKey, .creationDateKey], options: [.skipsHiddenFiles]) {
                let info = try file.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey, .fileSizeKey, .creationDateKey])
                guard info.isRegularFile == true, info.isSymbolicLink != true else { continue }
                files.append(RemoteDownload(url: file, bytes: Int64(info.fileSize ?? 0), date: info.creationDate ?? .distantPast))
            }
        }
        return files.sorted { $0.date > $1.date }
    }
    func prepare(_ name: String) throws -> URL {
        let files = try scan()
        let directories = try folders()
        var used: Int64 = 0
        // Include unfinished/hidden regular files as well: a failed marker commit
        // must not make disk usage disappear from the next reservation.
        for folder in directories {
            for file in try FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: [.isRegularFileKey, .isSymbolicLinkKey, .fileSizeKey]) {
                let info = try file.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey, .fileSizeKey])
                if info.isRegularFile == true && info.isSymbolicLink != true {
                    used = min(libraryLimit, used + min(libraryLimit, Int64(info.fileSize ?? 0)))
                }
            }
        }
        // Reserve one protocol-sized transfer; completed downloads are never evicted silently.
        guard files.count < 128, directories.count < 128, used <= libraryLimit - fileLimit else {
            throw NSError(domain: "NetGo", code: 1, userInfo: [NSLocalizedDescriptionKey: "下载库空间不足，请导出并删除部分已下载文件（最多 128 项 / 4 GiB）"])
        }
        let folder = root.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        do { try Data().write(to: folder.appendingPathComponent(".pending"), options: .atomic) }
        catch { try? FileManager.default.removeItem(at: folder); throw error }
        return folder.appendingPathComponent(name)
    }
    func finish(_ url: URL, succeeded: Bool) throws {
        if !succeeded { try discard(url); return }
        let info = try url.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey, .fileSizeKey])
        guard info.isRegularFile == true, info.isSymbolicLink != true, Int64(info.fileSize ?? 0) <= fileLimit else {
            try discard(url)
            throw CocoaError(.fileReadCorruptFile)
        }
        try FileManager.default.removeItem(at: url.deletingLastPathComponent().appendingPathComponent(".pending"))
    }
    func discard(_ url: URL) throws {
        let folder = url.deletingLastPathComponent().standardizedFileURL
        guard folder.deletingLastPathComponent() == root,
              UUID(uuidString: folder.lastPathComponent) != nil else { throw CocoaError(.fileWriteNoPermission) }
        guard try folder.resourceValues(forKeys: [.isSymbolicLinkKey]).isSymbolicLink != true else {
            throw CocoaError(.fileWriteNoPermission)
        }
        try FileManager.default.removeItem(at: folder)
    }
}

@MainActor final class RemoteDownloads: ObservableObject {
    @Published private(set) var items: [RemoteDownload] = []
    @Published private(set) var loading = false
    @Published private(set) var error = ""
    private let storage: DownloadStorage
    private var pending: URL?
    private var preparing = false
    private var finalization: Task<Void, Never>?
    private var revision: UInt64 = 0

    init(root: URL = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
        .appendingPathComponent("NetGo Downloads", isDirectory: true)) {
        storage = DownloadStorage(root: root)
    }
    func destination(_ name: String) async throws -> URL {
        guard pending == nil, !preparing else {
            throw NSError(domain: "NetGo", code: 1, userInfo: [NSLocalizedDescriptionKey: "请等待当前下载完成或取消"])
        }
        guard !name.isEmpty, !name.hasPrefix("."), !name.contains("/"),
              !name.contains("\\"), !name.contains(":"), !name.contains("\0"), name.utf8.count <= 180 else {
            throw NSError(domain: "NetGo", code: 1, userInfo: [NSLocalizedDescriptionKey: "无效的远端文件名"])
        }
        preparing = true
        defer { preparing = false }
        await finalization?.value
        let url = try await storage.prepare(name)
        pending = url
        return url
    }
    func finish(path: String, succeeded: Bool) {
        guard let url = pending, url.path == path else { return }
        pending = nil
        finalization = Task { [weak self, storage] in
            do { try await storage.finish(url, succeeded: succeeded); self?.refresh() }
            catch { self?.error = "保存下载失败：" + error.localizedDescription }
        }
    }
    func refresh() {
        revision &+= 1
        guard !loading else { return }
        let version = revision
        loading = true
        Task { [weak self, storage] in
            let result: Result<[RemoteDownload], Error>
            do { result = .success(try await storage.scan()) } catch { result = .failure(error) }
            guard let self else { return }
            self.loading = false
            guard self.revision == version else { self.refresh(); return }
            switch result {
            case .success(let files): self.items = files; self.error = ""
            case .failure(let failure): self.error = "读取下载记录失败：" + failure.localizedDescription
            }
        }
    }
    func discard(_ url: URL) {
        guard url != pending else { return }
        Task { [weak self, storage] in
            do { try await storage.discard(url); self?.refresh() }
            catch { self?.error = "删除下载失败：" + error.localizedDescription }
        }
    }
}
