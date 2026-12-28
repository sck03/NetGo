import SwiftUI

private struct ViewerPermissions: View {
    @Binding var mask: UInt32
    var available: UInt32 = ClientContract.all
    @ViewBuilder private func option(_ label: String, _ bit: UInt32) -> some View {
        if available & bit != 0 {
            Toggle(label, isOn: Binding(get: { mask & bit != 0 }, set: { mask = $0 ? mask | bit : mask & ~bit }))
        }
    }
    var body: some View {
        DisclosureGroup(mask == ClientContract.view ? "本次权限 · 仅观看" : "本次权限 · 观看及 \(mask.nonzeroBitCount - 1) 项") {
            option("键鼠与触控", ClientContract.input)
            option("播放对方声音", ClientContract.audio)
            option("文本剪贴板", ClientContract.clipboard)
            option("上传文件", ClientContract.upload)
            option("下载文件", ClientContract.download)
            Button("恢复仅观看") { mask = ClientContract.view }.disabled(mask == ClientContract.view)
        }
    }
}

struct ClientDevices: View {
    @ObservedObject var model: ClientModel
    let openNetwork: () -> Void
    @State private var invitation = ""
    @State private var destination: String?
    @State private var search = ""
    @State private var readyOnly = false
    @State private var selectedHost: String?

    var body: some View {
        GeometryReader { size in
            ScrollView {
                let layout = size.size.width >= 750
                    ? AnyLayout(HStackLayout(alignment: .top, spacing: 16))
                    : AnyLayout(VStackLayout(spacing: 16))
                layout {
                    directPanel
                    siteRemotePanel
                }
            }
            .contentMargins(.horizontal, 16)
            .contentMargins(.vertical, 12)
            .background(RemotePalette.canvas)
        }
        .onChange(of: model.directDevice.code) { _, _ in validateInvitation() }
        .onChange(of: model.selected) { _, _ in selectedHost = nil; search = "" }
    }

    private func validateInvitation() {
        model.directRequest = ClientContract.view
        destination = model.directDevice.destination(invitation.trimmingCharacters(in: .whitespacesAndNewlines))
    }

    @ViewBuilder private var identityError: some View {
        Text(model.directDevice.error).font(.footnote).foregroundStyle(.red)
        Button("重试设备身份") { model.retryDirectIdentity() }
    }

    private var directPanel: some View {
        RemoteCard("独立直连", subtitle: "输入对方提供的邀请，无需站点账号") {
            HStack {
                TextField("粘贴直连邀请", text: $invitation)
                    .textFieldStyle(.roundedBorder).textInputAutocapitalization(.never).autocorrectionDisabled()
                    .onChange(of: invitation) { _, _ in validateInvitation() }
                if !invitation.isEmpty { Button("清空") { invitation = "" } }
            }
            if !model.directDevice.error.isEmpty { identityError }
            else if let destination {
                Label(destination, systemImage: "link").textSelection(.enabled).font(.footnote)
            } else if !invitation.isEmpty {
                Text("邀请无效，请粘贴另一台设备的完整邀请。").font(.footnote).foregroundStyle(.red)
            }
            ViewerPermissions(mask: $model.directRequest).disabled(destination == nil)
            Button { model.viewDirect(invitation) } label: {
                Label("连接远程桌面", systemImage: "arrow.right").frame(maxWidth: .infinity)
            }
            .buttonStyle(.borderedProminent).controlSize(.large).disabled(destination == nil)
            if !model.viewerMessage.isEmpty { Text(model.viewerMessage).font(.footnote).textSelection(.enabled) }
        }
    }

    private var siteRemotePanel: some View {
        RemoteCard("站点设备") {
            if model.remoteReady {
                HStack {
                    TextField("搜索已加载的设备", text: $search).textFieldStyle(.roundedBorder)
                    Button { model.loadHosts() } label: { Label("刷新主机", systemImage: "arrow.clockwise").labelStyle(.iconOnly) }
                        .disabled(model.hostsLoading)
                }
                let query = search.trimmingCharacters(in: .whitespacesAndNewlines)
                let peers = model.traffic?.peers ?? []
                let hosts = model.hosts.filter {
                    (!readyOnly || $0.ready) && (query.isEmpty || $0.name.localizedStandardContains(query) || $0.id.localizedStandardContains(query))
                }.sorted { $0.ready && !$1.ready }
                Toggle("只看可连接 · 已加载 \(model.hosts.count) 台", isOn: $readyOnly)
                if hosts.isEmpty && !model.hostsLoading {
                    Text("当前没有匹配的设备").foregroundStyle(.secondary)
                }
                LazyVStack(alignment: .leading, spacing: 12) {
                    ForEach(hosts) { host in
                        Button {
                            model.siteRequest = ClientContract.view
                            selectedHost = selectedHost == host.id ? nil : host.id
                        } label: {
                            Label(host.label, systemImage: "desktopcomputer").font(.subheadline).multilineTextAlignment(.leading)
                        }
                        if host.id == selectedHost {
                            Text(host.id).font(.caption.monospaced()).textSelection(.enabled)
                            if let peer = peers.first(where: { $0.id == host.id }) {
                                Text(peer.ip + " · " + peer.pathLabel).font(.footnote)
                            }
                        }
                        if host.ready && host.id == selectedHost {
                            ViewerPermissions(mask: $model.siteRequest, available: UInt32(host.capabilities))
                                .onChange(of: host.capabilities) { _, _ in model.siteRequest = ClientContract.view }
                            Button("连接此电脑") {
                                model.view(host)
                                selectedHost = nil
                            }.buttonStyle(.borderedProminent)
                        }
                    }
                }
                .onDisappear { selectedHost = nil; model.siteRequest = ClientContract.view }
                if model.hostsLoading { ProgressView("正在加载主机…") }
                if model.hostsHaveMore {
                    Button("加载更多主机") { model.loadHosts(more: true) }.disabled(model.hostsLoading)
                }
                Text(model.message).foregroundStyle(.secondary).font(.footnote)
            } else {
                Text("连接站点网络后，这里会显示已授权的设备。").foregroundStyle(.secondary)
                Button("前往网络", action: openNetwork).buttonStyle(.bordered)
            }
        }
    }

}
