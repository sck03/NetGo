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
        if available & ~ClientContract.view == 0 {
            Text("此电脑仅允许观看").font(.footnote).foregroundStyle(.secondary)
        } else {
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
}

struct ClientDevices: View {
    @Environment(\.scenePhase) private var scenePhase
    @ObservedObject var model: ClientModel
    let openNetwork: () -> Void
    @State private var password = ""
    private var passwordTooLong: Bool { password.utf8.count > ClientContract.maxAccessPasswordBytes }

    private func connect() {
        guard !passwordTooLong else { return }
        model.viewDirect(password: password)
        password = ""
    }
    private var invitation: Binding<String> {
        Binding(get: { model.directDraft.invite }, set: { text in
            let value = String(text.trimmingCharacters(in: .whitespacesAndNewlines).prefix(129))
            if value != model.directDraft.invite {
                model.directDraft = model.recentDirect.first { $0.invite == value } ?? .init(invite: value)
            }
        })
    }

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
    }

    @ViewBuilder private var identityError: some View {
        Text(model.directDevice.error).font(.footnote).foregroundStyle(.red)
        Button("重试设备身份") { model.retryDirectIdentity() }
    }

    private var directPanel: some View {
        let value = model.directDraft.invite
        let destination = value.isEmpty ? nil : model.directDevice.destination(value)
        return RemoteCard("连接远程电脑") {
            HStack {
                TextField("粘贴对方的完整邀请", text: invitation)
                    .textFieldStyle(.roundedBorder).textInputAutocapitalization(.never).autocorrectionDisabled()
                    .submitLabel(.go)
                    .onSubmit { if destination != nil { connect() } }
                if !value.isEmpty {
                    Button("清空", systemImage: "xmark.circle.fill") { model.directDraft = .init() }
                        .labelStyle(.iconOnly).frame(minWidth: 44, minHeight: 44)
                }
            }
            if !model.directDevice.error.isEmpty { identityError }
            else if let destination {
                Label("连接目标  \(destination)", systemImage: "link").textSelection(.enabled)
                Text("请核对设备码  \(value.split(separator: "@").last?.prefix(12) ?? "")…")
                    .font(.footnote).foregroundStyle(.secondary)
                SecureField("访问密码（可选，仅本次连接）", text: $password)
                    .textFieldStyle(.roundedBorder).textInputAutocapitalization(.never)
                    .autocorrectionDisabled().submitLabel(.go).onSubmit(connect)
                if passwordTooLong {
                    Text(remoteAccessMessage("remote_password_too_long"))
                        .font(.footnote).foregroundStyle(.red)
                }
                ViewerPermissions(mask: $model.directDraft.permissions)
                Button(action: connect) {
                    Label("连接远程桌面", systemImage: "arrow.right").frame(maxWidth: .infinity)
                }
                .buttonStyle(.borderedProminent).controlSize(.large)
                .disabled(passwordTooLong)
            } else if !value.isEmpty {
                Text("邀请无效，请粘贴另一台设备的完整邀请。").font(.footnote).foregroundStyle(.red)
            } else {
                Text("请对方在「共享本机」中开启共享并复制邀请，无需站点账号。")
                    .font(.subheadline).foregroundStyle(.secondary)
                recentDirect
            }
            if !model.viewerMessage.isEmpty { Text(model.viewerMessage).font(.footnote).textSelection(.enabled) }
        }
        .onChange(of: value) { password = "" }
        .onChange(of: scenePhase) { _, phase in
            if phase == .background { password = "" }
        }
        .onDisappear { password = "" }
    }

    @ViewBuilder private var recentDirect: some View {
        if !model.recentDirect.isEmpty {
            Divider()
            HStack {
                Text("最近直连 · 仅本次运行").font(.subheadline)
                Spacer()
                Button("清空记录") { model.recentDirect.removeAll() }.frame(minHeight: 44)
            }
            ForEach(model.recentDirect, id: \.invite) { item in
                if let host = model.directDevice.destination(item.invite) {
                    Button { model.directDraft = item } label: {
                        Label("填入邀请  \(host)", systemImage: "desktopcomputer")
                            .frame(maxWidth: .infinity, minHeight: 44)
                    }.buttonStyle(.bordered)
                }
            }
        }
    }

}
