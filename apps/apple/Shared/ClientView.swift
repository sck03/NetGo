import SwiftUI
import UniformTypeIdentifiers
#if os(macOS)
import AppKit
#else
import UIKit
#endif

private struct ViewerPermissions: View {
    @Binding var mask: UInt32
    private func option(_ label: String, _ bit: UInt32) -> some View {
        Toggle(label, isOn: Binding(get: { mask & bit != 0 }, set: { mask = $0 ? mask | bit : mask & ~bit }))
    }
    var body: some View {
        DisclosureGroup(mask == 1 ? "本次权限 · 仅观看" : "本次权限 · 观看及 \(mask.nonzeroBitCount - 1) 项") {
            option("键鼠与触控", 2)
            option("播放对方声音", 4)
            option("文本剪贴板", 8)
            option("上传文件", 16)
            option("下载文件", 32)
            Button("恢复仅观看") { mask = 1 }.disabled(mask == 1)
        }
    }
}

struct ClientView: View {
    @ObservedObject var model: ClientModel
    let remoteOnly: Bool
    init(model: ClientModel, remoteOnly: Bool = false) {_model=ObservedObject(wrappedValue:model);self.remoteOnly=remoteOnly}
    @State private var importing = false
    @Environment(\.scenePhase) private var scenePhase
    @State private var uploadEpoch: UInt64?
    @State private var invitation = ""
    @State private var destination: String?
    @State private var directAddress = ""
    @State private var directMapping = ""
    private var directPanel: some View {
        VStack(alignment: .leading, spacing: 12) {
            TextField("粘贴对方的直连邀请", text: $invitation).textFieldStyle(.roundedBorder).autocorrectionDisabled()
                .onChange(of: invitation) { _, value in
                    model.directRequest = 1
                    destination = model.directDevice.destination(value.trimmingCharacters(in: .whitespacesAndNewlines))
                }
            if let destination {
                Text("目标地址：" + destination).font(.caption).textSelection(.enabled)
            } else if !invitation.isEmpty {
                Text("邀请无效，请粘贴另一台设备的完整邀请。").font(.caption).foregroundStyle(.red)
            }
            if !model.directDevice.error.isEmpty {
                Text(model.directDevice.error).font(.caption).foregroundStyle(.red)
                Button("重试设备身份") { model.retryDirectIdentity() }
            }
            Text("本机设备码（重启后保持不变）：" + model.directDevice.code).font(.caption).textSelection(.enabled)
            ViewerPermissions(mask: $model.directRequest).disabled(destination == nil || model.remoteCapabilities != 0)
            Button("连接远程桌面") { model.viewDirect(invitation) }.buttonStyle(.borderedProminent)
                .disabled(destination == nil || model.remoteCapabilities != 0)
#if os(macOS)
            Divider()
            Label("共享此 Mac", systemImage: "desktopcomputer").font(.headline)
            TextField("共享使用的本机 IP", text: $directAddress).textFieldStyle(.roundedBorder).disabled(model.directSharing)
            TextField("已配置的对外 IP@端口（可选）", text: $directMapping).textFieldStyle(.roundedBorder).disabled(model.directSharing)
            hostQualityPicker
            Button("直连共享此 Mac") { model.shareDirect(directAddress, mapping: directMapping) }.disabled(directAddress.isEmpty || model.directSharing || model.directDevice.identity == nil)
            DisclosureGroup("已授权的控制端（\(model.directGrants.count)/12）") {
                ForEach(model.directGrants) { item in
                    VStack(alignment:.leading) {
                        Text(item.code).font(.caption).textSelection(.enabled)
                        Text(item.description).font(.caption)
                        Button("撤销并停止共享",role:.destructive) { model.revokeDirect(item.code) }
                    }
                }
                if model.directGrants.isEmpty { Text("在本机确认连接时，可选择免确认 1、7 或 30 天。").font(.caption) }
            }
            Toggle("允许上述已授权设备在用户登录后恢复共享（原 IP）",isOn:Binding(
                get:{model.directResume},set:{model.setDirectResume($0,address:directAddress,mapping:directMapping)}))
            if !model.directInvitation.isEmpty {
                Text(model.directInvitation).textSelection(.enabled).font(.caption)
            }
            if model.directSharing { Button("停止直连共享") { model.stopSharing() } }
            Text(model.sharingMessage).font(.caption)
            Text("授权增删或替换后需重新勾选登录恢复。锁屏会停止共享，不提供登录前或安全桌面控制。").font(.caption)
#endif
        }
        .onChange(of:model.directDevice.code) { _, _ in
            model.directRequest=1;destination=model.directDevice.destination(invitation.trimmingCharacters(in:.whitespacesAndNewlines))
        }
#if os(macOS)
        .onAppear {
            if directAddress.isEmpty, let saved=model.directDevice.state(), !saved.resume.isEmpty {
                directAddress=saved.resume;directMapping=saved.mapping
            }
        }
#endif
    }
    var body: some View {
        GeometryReader { geometry in
            VStack(alignment: .leading, spacing: 16) {
                VStack(alignment: .leading, spacing: 4) {
                    Text("NetGo 远程桌面").font(.title2.bold())
                    Text("连接设备与本机共享独立管理").font(.caption).foregroundStyle(.secondary)
                }
                workspace(width: geometry.size.width, height: geometry.size.height)
            }.padding(16).background(RemotePalette.canvas)
        }
        .tint(RemotePalette.accent).buttonStyle(.bordered).controlSize(.large)
#if os(iOS)
        .scrollDismissesKeyboard(.interactively)
#endif
        .onAppear { model.setVisible(scenePhase == .active) }
        .onDisappear { model.setVisible(false) }
        .onChange(of: scenePhase) { _, value in model.setVisible(value == .active) }
        .modifier(ClientImport(model: model, importing: $importing, uploadEpoch: uploadEpoch))
    }
    @ViewBuilder private func workspace(width: CGFloat, height: CGFloat) -> some View {
        if width >= 900 {
            HStack(alignment: .top, spacing: 16) {
                ScrollView { connectionContent }.frame(width: 320)
                ScrollView { session(height: height) }.frame(maxWidth: .infinity)
            }
        } else {
            ScrollView {
                VStack(spacing: 16) {
#if os(macOS)
                    connectionContent
#else
                    if model.remoteCapabilities == 0 { connectionContent }
#endif
                    session(height: height)
                }
            }
        }
    }
    private func session(height: CGFloat) -> some View {
        RemoteSessionView(model: model, stageHeight: max(200, min(520, height * 0.55))) {
            uploadEpoch = model.transfers.epoch; importing = true
        }
    }
    private var connectionContent: some View {
        VStack(alignment: .leading, spacing: 16) {
            if !remoteOnly { siteNetworkPanel }
            RemoteCard("连接远程设备", subtitle: "独立直连 · 无需站点账号") { directPanel }
            if !remoteOnly { siteRemotePanel }
        }
    }
    private var siteNetworkPanel: some View {
        RemoteCard("站点网络") {
            HStack { Text("连接账号").font(.subheadline); Spacer(); Button("导入站点") { uploadEpoch = nil; importing = true } }
            Picker("站点",selection:$model.selected) { ForEach(model.sites) { Text($0.name).tag($0.id) } }
            TextField("账号",text:$model.alias).textFieldStyle(.roundedBorder)
            SecureField("密码",text:$model.password).textFieldStyle(.roundedBorder)
            Toggle("替换此账号的其他连接",isOn:$model.replaceSessions).disabled(model.connected)
            Toggle("通过旁路由访问互联网（需要账号授权）",isOn:$model.internet).disabled(model.connected)
            HStack { Button("连接") { model.connect() }.disabled(model.connected); Button("断开") { model.disconnect() }; Spacer(); Text(model.message).font(.caption) }
            if model.connected && !model.traffic.isEmpty { Text(model.traffic).font(.caption).monospacedDigit() }
            ForEach(model.resources,id: \.self) { Text($0).font(.caption) }
        }
    }
    private var siteRemotePanel: some View {
        RemoteCard("站点远程桌面") {
            Button("刷新主机") { model.loadHosts() }.disabled(!model.remoteReady || model.hostsLoading)
            ViewerPermissions(mask: $model.siteRequest).disabled(model.remoteCapabilities != 0)
                .onChange(of: model.selected) { _, _ in model.siteRequest = 1 }
            VStack(alignment: .leading, spacing: 8) { ForEach(model.hosts) { host in Button(host.label) { model.view(host) }
                .disabled(!host.ready || !model.remoteReady || model.remoteCapabilities != 0) } }
            if model.hostsLoading { ProgressView("正在加载主机…") }
            if model.hostsHaveMore { Button("加载更多主机") { model.loadHosts(more: true) }.disabled(model.hostsLoading || !model.remoteReady) }
#if os(macOS)
            Divider()
            Text("此 Mac 的站点桌面共享")
            Toggle("无人值守：保存凭据并在登录后恢复（连接前开启）", isOn: Binding(get: { model.sharing.requested }, set: model.setUnattended))
                .disabled(model.connected && !model.sharing.requested)
            Text(model.sharing.status).font(.caption)
            hostQualityPicker
            HStack {
                Button("共享此 Mac") { model.shareDesktop() }.disabled(!model.remoteReady || model.directSharing)
                Button("停止站点共享") { model.stopSharing() }.disabled(model.directSharing)
            }
            if !model.directSharing { Text(model.sharingMessage).font(.caption) }
            Divider()
#endif
        }
    }
#if os(macOS)
    private var hostQualityPicker: some View {
        Picker("本机共享画质（下次连接生效）",selection:$model.hostQuality) {
            Text("默认").tag(0);Text("省流 15 FPS").tag(1);Text("均衡 30 FPS").tag(2)
            Text("清晰 30 FPS").tag(3);Text("流畅 60 FPS").tag(4)
        }
    }
#endif
}

private struct ClientImport: ViewModifier {
    @ObservedObject var model: ClientModel
    @Binding var importing: Bool
    let uploadEpoch: UInt64?
    func body(content: Content) -> some View {
        content
        .fileImporter(isPresented:$importing,allowedContentTypes:uploadEpoch == nil ? [.json]:[.item],allowsMultipleSelection:false) { result in
            do {
                guard let url=try result.get().first else {return}
                if let uploadEpoch { model.upload(url, for: uploadEpoch); return }
                model.importSite(from: url)
            } catch { model.message = error.localizedDescription }
        }
        .alert("确认新的站点身份",isPresented:$model.confirmTrust) {
            Button("取消",role:.cancel) { model.cancelImport() }
            Button("确认管理员提供的配置") { model.approveImport() }
        } message: { Text("导入文件更改了站点地址或证书。请确认文件来自你的服务器管理员后继续。") }
    }
}
