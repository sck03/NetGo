import SwiftUI
import UniformTypeIdentifiers

private enum ClientPage: String, CaseIterable, Identifiable {
    case devices = "设备", network = "网络", transfers = "传输", identity = "本机"
    var id: Self { self }
    var icon: String {
        switch self {
        case .devices: return "desktopcomputer"
        case .network: return "network"
        case .transfers: return "arrow.left.arrow.right"
        case .identity: return "person.crop.circle"
        }
    }
    var label: some View { Label(rawValue, systemImage: icon) }
}

struct ClientView: View {
    @ObservedObject var model: ClientModel
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.horizontalSizeClass) private var width
    @State private var importing = false
    @State private var uploadEpoch: UInt64?
    @State private var page = ClientPage.devices
    @State private var wakeOwner = UUID()

    var body: some View {
        Group {
            if model.viewing {
                RemoteSessionView(model: model) {
                    uploadEpoch = model.transfers.epoch
                    importing = true
                }
            } else if width == .regular {
                NavigationSplitView {
                    List(ClientPage.allCases, selection: Binding<ClientPage?>(
                        get: { page }, set: { if let value = $0 { page = value } }
                    )) { item in
                        NavigationLink(value: item) { item.label }
                    }
                    .navigationTitle("NetGo")
                } detail: {
                    content(page).navigationTitle(page.rawValue)
                }
            } else {
                TabView(selection: $page) {
                    ForEach(ClientPage.allCases) { item in
                        NavigationStack { content(item).navigationTitle(item.rawValue) }
                            .tabItem { item.label }.tag(item)
                    }
                }
            }
        }
        .tint(RemotePalette.accent)
        .scrollDismissesKeyboard(.interactively)
        .onAppear {
            updateVisibility()
            model.directory.setVisible(scenePhase == .active && page == .devices && !model.viewing)
        }
        .onDisappear {
            model.setVisible(false)
            model.setRemoteVisible(false)
            RemoteScreenAwake.set(wakeOwner, enabled: false)
            model.directory.setVisible(false)
        }
        .onChange(of: scenePhase) { _, _ in updateVisibility() }
        .onChange(of: importing) { _, _ in updateVisibility() }
        .onChange(of: model.viewing) { _, _ in updateVisibility() }
        .onChange(of: model.viewerEnded) { _, _ in updateVisibility() }
        .onChange(of: scenePhase == .active && page == .devices && !model.viewing) { _, visible in
            model.directory.setVisible(visible)
        }
        .modifier(ClientImport(model: model, importing: $importing, uploadEpoch: uploadEpoch))
    }

    private func updateVisibility() {
        let active = scenePhase == .active
        model.setVisible(active)
        model.setRemoteVisible(active && !importing)
        RemoteScreenAwake.set(wakeOwner, enabled: active && !importing && model.viewing && !model.viewerEnded)
        // Native file selection and temporary inactive states preserve the
        // session. A real background/lock transition always stops the viewer.
        if scenePhase == .background { model.suspendViewer() }
    }

    @ViewBuilder private func content(_ item: ClientPage) -> some View {
        switch item {
        case .devices:
            ClientDevices(model: model) { page = .network }
        case .network:
            SiteNetwork(model: model, openDevices: { page = .devices }) {
                uploadEpoch = nil
                importing = true
            }
        case .transfers:
            List {
                Section("最近一次会话") { TransferHistory(queue: model.queue) }
                Section { RemoteDownloadsView(store: model.queue.downloads) }
            }.buttonStyle(.borderless)
        case .identity:
            List {
                Section("本机设备码") {
                    if model.directDevice.code.isEmpty {
                        Text(model.directDevice.error).font(.footnote).foregroundStyle(.red)
                        Button("重试设备身份") { model.retryDirectIdentity() }
                    } else {
                        Text(model.directDevice.code).font(.system(.body, design: .monospaced)).textSelection(.enabled)
                        ShareLink(item: model.directDevice.code) { Label("分享设备码", systemImage: "square.and.arrow.up") }
                    }
                }
                Section("关于") {
                    LabeledContent("NetGo", value: Bundle.main.object(forInfoDictionaryKey: "NetGoBuildVersion") as? String ?? "")
                    Text("默认申请键鼠、声音、剪贴板和双向文件权限，可在连接前调整。实际权限以对方授权和平台能力为准。")
                        .font(.footnote).foregroundStyle(.secondary)
                }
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
            } catch {
                if uploadEpoch != nil { model.viewerMessage = error.localizedDescription }
                else { model.message = error.localizedDescription }
            }
        }
        .alert(model.trustChanged ? "请重新核对站点地址和证书" : "核对站点配置", isPresented: $model.confirmTrust) {
            Button("取消",role:.cancel) { model.cancelImport() }
            Button(model.trustChanged ? "信任并更新" : "确认导入") { model.approveImport() }
        } message: { Text((model.trustChanged ? "请先向管理员核实地址与指纹。\n\n" : "") + model.importSummary) }
    }
}
