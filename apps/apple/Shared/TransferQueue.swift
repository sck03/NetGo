import Foundation
import Combine

struct TransferRow: Identifiable {
    let id: UInt64
    let name: String
    let upload: Bool
    let progress: TransferProgress
    let queued: Bool
    var done: Bool
    var error: String

    var summary: String {
        if !error.isEmpty { return remoteAccessMessage(error) }
        if done { return "已完成 · " + dataSize(progress.size) }
        if queued { return "排队中" }
        let eta = progress.etaSeconds.map { " · 约 \($0) 秒" } ?? ""
        return "\(dataSize(progress.bytes)) / \(dataSize(progress.size)) · \(dataSize(progress.bytesPerSecond))/s" + eta
    }
}

// Native IDs restart for each viewer. Keep only the last session's bounded, path-free history.
@MainActor final class TransferQueue: ObservableObject {
    @Published private(set) var rows: [TransferRow] = []
    @Published private(set) var files: [String] = []
    @Published private(set) var after = ""
    private var session: UInt64 = 0
    private var upload: (session: UInt64, url: URL, scoped: Bool)?
    private var download: (session: UInt64, url: URL)?
    let downloads: RemoteDownloads

    init(downloads: RemoteDownloads) { self.downloads = downloads }

    func begin(_ generation: UInt64) {
        session = generation
        rows = []
        clearFiles()
    }

    func clearFiles() {
        if !files.isEmpty { files = [] }
        if !after.isEmpty { after = "" }
    }

    func page(_ data: [String: Any]) {
        guard let entries = data["files"] as? [[String: Any]] else { return }
        files = entries.compactMap { $0["name"] as? String }
        after = data["next_after"] as? String ?? ""
    }

    func clearFinished() { rows.removeAll { $0.done } }

    func receive(_ value: [String: Any], for generation: UInt64) {
        let done = value["done"] as? Bool == true
        let uploading = value["action"] as? String == "upload"
        let error = value["error"] as? String ?? ""
        if done, let path = value["path"] as? String {
            if uploading, upload?.session == generation, upload?.url.path == path { releaseUpload() }
            if !uploading, download?.session == generation, download?.url.path == path {
                downloads.finish(path: path, succeeded: error.isEmpty)
                download = nil
            }
        }
        guard generation == session, let id = value["transfer_id"] as? UInt64, id != 0,
              let data = try? JSONSerialization.data(withJSONObject: value),
              let progress = try? JSONDecoder().decode(TransferProgress.self, from: data) else { return }
        let row = TransferRow(id: id, name: value["name"] as? String ?? "", upload: uploading, progress: progress,
                              queued: value["queued"] as? Bool == true, done: done, error: error)
        if let index = rows.firstIndex(where: { $0.id == id }) {
            if !rows[index].done { rows[index] = row }
        } else {
            rows.insert(row, at: 0)
            if rows.count > 24, let last = rows.lastIndex(where: { $0.done }) { rows.remove(at: last) }
        }
    }

    // Invoked after the worker has joined even if it could not emit a final event.
    func drain(_ generation: UInt64) {
        if upload?.session == generation { releaseUpload() }
        if let current = download, current.session == generation {
            downloads.finish(path: current.url.path, succeeded: false)
            download = nil
        }
        guard generation == session else { return }
        for index in rows.indices where !rows[index].done {
            rows[index].done = true
            rows[index].error = "remote_transfer_cancelled"
        }
    }

    func reserveUpload(_ url: URL) -> Bool {
        guard upload == nil else { return false }
        upload = (session, url, url.startAccessingSecurityScopedResource())
        return true
    }

    func releaseUpload() {
        if let upload, upload.scoped { upload.url.stopAccessingSecurityScopedResource() }
        upload = nil
    }

    func reserveDownload(_ url: URL) { download = (session, url) }
}
