import SwiftUI
import UniformTypeIdentifiers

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
    @Environment(\.scenePhase) private var scenePhase
    @State private var importing = false
    @State private var uploadEpoch: UInt64?
    @State private var invitation = ""
    @State private var destination: String?
    @State private var search = ""
    @State private var page = Page.devices
    private enum Page { case devices, network, transfers, identity }

    var body: some View {
        TabView(selection: $page) {
            NavigationStack {
                devices.navigationTitle(model.viewing ? "远程会话" : "设备")
                    .navigationBarTitleDisplayMode(model.viewing ? .inline : .large)
            }
            .tabItem { Label("设备", systemImage: "desktopcomputer") }.tag(Page.devices)
            NavigationStack { network.navigationTitle("站点网络") }
                .tabItem { Label("网络", systemImage: "network") }.tag(Page.network)
            NavigationStack {
                List {
                    Section("当前会话") {
                        if model.viewing {
                            TransferTools(model: model, upload: upload)
                        } else {
                            Label("连接设备后可传输文件", systemImage: "folder").foregroundStyle(.secondary)
                        }
                        if !model.viewerMessage.isEmpty { Text(model.viewerMessage).font(.footnote) }
                    }
                    Section { RemoteDownloadsView(store: model.downloads) }
                }.buttonStyle(.borderless).navigationTitle("文件传输")
            }
            .tabItem { Label("传输", systemImage: "arrow.left.arrow.right") }.tag(Page.transfers)
            NavigationStack {
                List {
                    Section("本机设备码") {
                        if model.directDevice.code.isEmpty {
                            identityError
                        } else {
                            Text(model.directDevice.code).font(.system(.body, design: .monospaced)).textSelection(.enabled)
                            ShareLink(item: model.directDevice.code) { Label("分享设备码", systemImage: "square.and.arrow.up") }
                        }
                    }
                    Section("关于") {
                        LabeledContent("NetGo", value: Bundle.main.object(forInfoDictionaryKey: "NetGoBuildVersion") as? String ?? "")
                        Text("每次连接默认仅观看。键鼠、声音、剪贴板和文件访问均需单独申请。")
                            .font(.footnote).foregroundStyle(.secondary)
                    }
                }.navigationTitle("本机")
            }
            .tabItem { Label("本机", systemImage: "person.crop.circle") }.tag(Page.identity)
        }
        .tint(RemotePalette.accent)
        .scrollDismissesKeyboard(.interactively)
        .onAppear { model.setVisible(scenePhase == .active) }
        .onDisappear { model.setVisible(false) }
        .onChange(of: scenePhase) { _, value in model.setVisible(value == .active) }
        .onChange(of: model.remoteReady) { _, ready in if ready { model.loadHosts() } }
        .onChange(of: model.directDevice.code) { _, _ in validateInvitation() }
        .modifier(ClientImport(model: model, importing: $importing, uploadEpoch: uploadEpoch))
    }

    private func upload() {
        uploadEpoch = model.transfers.epoch
        importing = true
    }

    private func validateInvitation() {
        model.directRequest = 1
        destination = model.directDevice.destination(invitation.trimmingCharacters(in: .whitespacesAndNewlines))
    }

    @ViewBuilder private var devices: some View {
        GeometryReader { size in
            ScrollView {
                if model.viewing {
                    RemoteSessionView(model: model, stageHeight: max(185, size.size.height * 0.58), upload: upload)
                } else {
                    let layout = size.size.width >= 750
                        ? AnyLayout(HStackLayout(alignment: .top, spacing: 16))
                        : AnyLayout(VStackLayout(spacing: 16))
                    layout {
                        directPanel
                        siteRemotePanel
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
        RemoteCard("独立直连", subtitle: "输入对方提供的邀请，无需站点账号") {
            TextField("粘贴直连邀请", text: $invitation)
                .textFieldStyle(.roundedBorder).textInputAutocapitalization(.never).autocorrectionDisabled()
                .onChange(of: invitation) { _, _ in validateInvitation() }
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
                ViewerPermissions(mask: $model.siteRequest)
                LazyVStack(alignment: .leading, spacing: 14) {
                    ForEach(model.hosts.filter { search.isEmpty || $0.name.localizedStandardContains(search) }) { host in
                        Button { model.view(host) } label: {
                            Label(host.label, systemImage: "desktopcomputer").font(.subheadline).multilineTextAlignment(.leading)
                        }.disabled(!host.ready)
                    }
                }
                if model.hostsLoading { ProgressView("正在加载主机…") }
                if model.hostsHaveMore {
                    Button("加载更多主机") { model.loadHosts(more: true) }.disabled(model.hostsLoading)
                }
                Text(model.message).foregroundStyle(.secondary).font(.footnote)
            } else {
                Text("连接站点网络后，这里会显示已授权的设备。").foregroundStyle(.secondary)
                Button("前往网络") { page = .network }.buttonStyle(.bordered)
            }
        }
    }

    private var network: some View {
        Form {
            Section {
                Label(model.message, systemImage: model.connected ? "network" : "network.slash")
                if !model.traffic.isEmpty { Text(model.traffic).font(.footnote).monospacedDigit() }
            }
            Section("站点") {
                if !model.sites.isEmpty {
                    Picker("当前站点", selection: $model.selected) {
                        ForEach(model.sites) { Text($0.name).tag($0.id) }
                    }.disabled(model.connected)
                }
                Button { uploadEpoch = nil; importing = true } label: {
                    Label("导入站点配置", systemImage: "square.and.arrow.down")
                }.disabled(model.connected)
            }
            if model.connected {
                Section { Button("断开站点网络", role: .destructive) { model.disconnect() } }
            } else if !model.sites.isEmpty {
                Section("连接账号") {
                    TextField("账号", text: $model.alias).textContentType(.username).textInputAutocapitalization(.never).autocorrectionDisabled()
                    SecureField("密码", text: $model.password).textContentType(.password)
                    Toggle("替换此账号的其他连接", isOn: $model.replaceSessions)
                    Toggle("通过旁路由访问互联网", isOn: $model.internet)
                    Button("连接站点") { model.connect() }.disabled(model.alias.isEmpty || model.password.isEmpty)
                }
            }
            if !model.resources.isEmpty {
                Section("可访问资源") { ForEach(model.resources, id: \.self) { Text($0) } }
            }
        }
    }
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
