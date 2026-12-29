import Foundation

extension ClientModel {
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
