import SwiftUI

struct ViewerPermissions: View {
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

    var body: some View {
        GeometryReader { size in
            ScrollView {
                VStack(spacing: 16) {
                    directPanel
                    if model.remoteReady {
                        DeviceDirectory(directory: model.directory, peers: model.traffic?.peers ?? [],
                            wide: size.size.width >= 800, connect: model.view)
                    } else {
                        RemoteCard("站点设备") {
                            Label(model.connected ? model.message : "连接站点网络后，可浏览已授权的设备。", systemImage: "network")
                                .foregroundStyle(.secondary)
                            Button(model.connected ? "查看网络状态" : "前往网络", action: openNetwork).buttonStyle(.bordered)
                        }
                    }
                }
            }
            .contentMargins(.horizontal, 16)
            .contentMargins(.vertical, 12)
            .background(RemotePalette.canvas)
        }
        .onChange(of: model.directDevice.code) { _, _ in validateInvitation() }
        .onDisappear { model.directRequest = ClientContract.view }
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
                    .submitLabel(.go)
                    .onSubmit { if destination != nil { model.viewDirect(invitation) } }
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

}
