import SwiftUI

struct RemoteDownloadsView: View {
    @ObservedObject var store: RemoteDownloads
    @State private var visible = 20
    @State private var deleting: URL?
    @State private var confirmDelete = false
    var body: some View {
        DisclosureGroup("已下载文件（\(store.items.count)）") {
            HStack {
                Button("刷新记录") { store.refresh() }.disabled(store.loading)
                if store.loading { ProgressView() }
                Spacer()
                Text(ByteCountFormatter.string(fromByteCount: store.items.reduce(0) { $0 + $1.bytes }, countStyle: .file)).font(.caption)
            }
            if !store.error.isEmpty { Text(store.error).foregroundStyle(.red).font(.caption) }
            if store.items.isEmpty && !store.loading { Text("暂无已完成的下载").font(.caption) }
            ScrollView {
                LazyVStack {
                    ForEach(store.items.prefix(visible)) { file in
                        HStack {
                            Text(file.url.lastPathComponent).lineLimit(1)
                            Spacer()
                            ShareLink("导出", item: file.url)
                            Button("删除", role: .destructive) { deleting = file.url; confirmDelete = true }
                        }
                    }
                }
            }.frame(maxHeight: 180)
            if store.items.count > visible { Button("显示更多") { visible += 20 } }
        }
        .onAppear { store.refresh() }
        .confirmationDialog("删除此下载文件？", isPresented: $confirmDelete) {
            Button("删除文件", role: .destructive) { if let url = deleting { store.discard(url) }; deleting = nil }
            Button("取消", role: .cancel) { deleting = nil }
        }
    }
}
