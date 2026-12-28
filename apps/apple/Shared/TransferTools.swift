import SwiftUI

struct TransferTools: View {
    @ObservedObject var model: ClientModel
    @ObservedObject var queue: TransferQueue
    let upload: () -> Void

    var body: some View {
        let version = model.transfers.epoch
        Button("上传文件", action: upload).disabled(!model.transfers.allowsUpload(version))
        Menu("下载文件") {
            Button("刷新列表") { list("", version: version) }
            ForEach(queue.files, id: \.self) { name in
                Button(name) { model.download(name, for: version) }
            }
            if !queue.after.isEmpty { Button("下一页") { list(queue.after, version: version) } }
        }.disabled(!model.transfers.allowsDownload(version))
        if queue.rows.contains(where: { !$0.done }) {
            Button("取消全部传输", role: .destructive) { model.cancelTransfer() }
        }
        TransferHistory(queue: queue, cancel: { model.cancelTransfer(id: $0) })
        RemoteDownloadsView(store: queue.downloads)
    }

    private func list(_ after: String, version: UInt64) {
        guard model.transfers.allowsDownload(version) else { return }
        model.viewer.command(["action": "file.list", "after": after])
    }
}

struct TransferHistory: View {
    @ObservedObject var queue: TransferQueue
    var cancel: ((UInt64) -> Void)? = nil

    var body: some View {
        if queue.rows.isEmpty {
            Label("暂无传输记录", systemImage: "folder").foregroundStyle(.secondary)
        }
        ForEach(queue.rows) { row in
            VStack(alignment: .leading, spacing: 8) {
                Text((row.upload ? "上传 · " : "下载 · ") + row.name).font(.subheadline.bold())
                Text(row.summary).font(.caption).monospacedDigit()
                if !row.done, let cancel {
                    if row.progress.size > 0 {
                        ProgressView(value: Double(row.progress.bytes), total: Double(row.progress.size))
                    }
                    Button("取消此任务") { cancel(row.id) }
                }
            }
        }
        if queue.rows.contains(where: { $0.done }) {
            Button("清除已结束任务") { queue.clearFinished() }
        }
    }
}
