import Foundation
import Combine

struct RemoteDownload: Identifiable, Sendable {
    let url: URL
    let bytes: Int64
    let date: Date
    var id: URL { url }
}

// Disk work stays off the UI actor. Completed files survive reconnects and app
// restarts; only explicitly selected downloads or failed transfers are removed.
@MainActor final class RemoteDownloads: ObservableObject {
    @Published private(set) var items: [RemoteDownload] = []
    @Published private(set) var loading = false
    @Published private(set) var error = ""
    private let root: URL
    private var pending: URL?
    private var preparing = false
    private var revision: UInt64 = 0

    init(root: URL = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
        .appendingPathComponent("NetGo Downloads", isDirectory: true)) {
        self.root = root
    }

    func destination(_ name: String) async throws -> URL {
        guard pending == nil, !preparing else {
            throw NSError(domain: "NetGo", code: 1, userInfo: [NSLocalizedDescriptionKey: "请等待当前下载完成或取消"])
        }
        guard !name.isEmpty, !name.hasPrefix("."), !name.contains("/"),
              !name.contains("\\"), !name.contains(":"), !name.contains("\0"), name.utf8.count <= 180 else {
            throw NSError(domain: "NetGo", code: 1, userInfo: [NSLocalizedDescriptionKey: "无效的远端文件名"])
        }
        let folder = root.appendingPathComponent(UUID().uuidString, isDirectory: true)
        preparing = true
        defer { preparing = false }
        let url = try await Task.detached {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            return folder.appendingPathComponent(name)
        }.value
        pending = url
        return url
    }

    func finish(path: String, succeeded: Bool) {
        guard let url = pending, url.path == path else { return }
        pending = nil
        if succeeded { refresh() } else { discard(url) }
    }

    func refresh() {
        revision &+= 1
        guard !loading else { return }
        let version = revision
        let directory = root
        loading = true
        Task { [weak self] in
            let result = await Task.detached { Result { try Self.scan(directory) } }.value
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
        let folder = url.deletingLastPathComponent().standardizedFileURL
        guard folder.deletingLastPathComponent() == root.standardizedFileURL,
              UUID(uuidString: folder.lastPathComponent) != nil else { return }
        Task { [weak self] in
            do {
                try await Task.detached {
                    // Never follow a replacement link out of the download library.
                    guard try folder.resourceValues(forKeys: [.isSymbolicLinkKey]).isSymbolicLink != true else {
                        throw CocoaError(.fileWriteNoPermission)
                    }
                    try FileManager.default.removeItem(at: folder)
                }.value
                self?.refresh()
            } catch { self?.error = "删除下载失败：" + error.localizedDescription }
        }
    }

    nonisolated private static func scan(_ root: URL) throws -> [RemoteDownload] {
        let fm = FileManager.default
        guard fm.fileExists(atPath: root.path) else { return [] }
        var files: [RemoteDownload] = []
        for folder in try fm.contentsOfDirectory(at: root, includingPropertiesForKeys: [.isDirectoryKey, .isSymbolicLinkKey], options: [.skipsHiddenFiles]) {
            let kind = try folder.resourceValues(forKeys: [.isDirectoryKey, .isSymbolicLinkKey])
            guard UUID(uuidString: folder.lastPathComponent) != nil, kind.isDirectory == true, kind.isSymbolicLink != true else { continue }
            for file in try fm.contentsOfDirectory(at: folder, includingPropertiesForKeys: [.isRegularFileKey, .isSymbolicLinkKey, .fileSizeKey, .creationDateKey], options: [.skipsHiddenFiles]) {
                let info = try file.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey, .fileSizeKey, .creationDateKey])
                guard info.isRegularFile == true, info.isSymbolicLink != true else { continue }
                files.append(RemoteDownload(url: file, bytes: Int64(info.fileSize ?? 0), date: info.creationDate ?? .distantPast))
            }
        }
        return files.sorted { $0.date > $1.date }
    }
}
