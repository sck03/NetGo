import SwiftUI

struct SiteNetwork: View {
    @ObservedObject var model: ClientModel
    let openDevices: () -> Void
    let importSite: () -> Void
    @State private var confirmForget = false

    var body: some View {
        Form {
            Section("连接状态") {
                Label(model.message, systemImage: model.connected ? "network" : "network.slash")
                LabeledContent("系统 VPN", value: model.phase.message)
                if model.connected {
                    if let snapshot = model.snapshot {
                        if !snapshot.user_name.isEmpty { LabeledContent("当前账号", value: snapshot.user_name) }
                        if !snapshot.control_candidate.isEmpty { LabeledContent("控制入口", value: snapshot.control_candidate) }
                        if let expiry = snapshot.lease?.expires_at, let date = siteDate(expiry) {
                            LabeledContent("租约到期", value: date.formatted(date: .abbreviated, time: .standard))
                        }
                        LabeledContent("互联网出口", value: snapshot.internet ? "已启用" : "未启用")
                    }
                    LabeledContent("站点远控", value: model.remoteReady ? "可浏览已授权设备" : "暂不可用")
                }
            }
            if let data = model.traffic { TrafficSection(data: data) }
            Section("站点") {
                if !model.sites.isEmpty {
                    Picker("当前站点", selection: $model.selected) {
                        ForEach(model.sites) { Text($0.name).tag($0.id) }
                    }.disabled(model.connected)
                }
                if !model.connected {
                    Button(action: importSite) {
                        Label("从文件导入", systemImage: "square.and.arrow.down")
                    }
                    PasteButton(payloadType: String.self) { values in
                        if let raw = values.first { model.importSite(Data(raw.utf8)) }
                    }.buttonBorderShape(.capsule)
                    Text("可粘贴管理员提供的 JSON 配置，最大 1 MiB。").font(.footnote).foregroundStyle(.secondary)
                }
            }
            if model.connected {
                Section {
                    if model.remoteReady {
                        Button(action: openDevices) { Label("查看站点设备", systemImage: "desktopcomputer") }
                    }
                    Button("断开站点网络", role: .destructive) { model.disconnect() }
                }
            } else if model.sites.contains(where: { $0.id == model.selected && $0.requiresImport }) {
                Section { Text("站点配置不可用，请从管理员处获取新配置并重新导入。") }
            } else if !model.sites.isEmpty {
                Section("连接账号") {
                    TextField("账号", text: $model.alias).textContentType(.username).textInputAutocapitalization(.never).autocorrectionDisabled()
                    SecureField("密码", text: $model.password).textContentType(.password)
                    Toggle("在本机钥匙串中记住登录", isOn: $model.remember)
                    Toggle("通过旁路由访问互联网（需授权）", isOn: $model.internet)
                    DisclosureGroup("连接冲突选项") {
                        Toggle("断开此账号的其他连接并重试", isOn: $model.replaceSessions)
                    }
                    Button("连接站点") { model.connect() }
                        .disabled(model.alias.isEmpty || model.password.isEmpty)
                        .onChange(of: model.alias) { _, _ in model.replaceSessions = false }
                    Button("恢复已保存的登录") { model.connect(restore: true) }
                    Button("忘记登录", role: .destructive) { confirmForget = true }
                        .confirmationDialog("清除当前站点保存的登录信息？", isPresented: $confirmForget) {
                            Button("忘记登录", role: .destructive) { model.forgetLogin() }
                            Button("取消", role: .cancel) {}
                        }
                }
            }
            if let resources = model.snapshot?.resources, !resources.isEmpty {
                Section("已授权资源 · \(resources.count)") {
                    ForEach(resources.indices, id: \.self) { Text(resources[$0]).textSelection(.enabled) }
                }
            }
        }
        .disabled(model.forgetting)
    }
}

private struct TrafficSection: View {
    let data: SiteSnapshot.Traffic
    var body: some View {
        Section(data.stats_stale ? "上次网络统计" : "网络状态") {
            LabeledContent("虚拟地址", value: data.ip)
            if let gateway = data.peers.first(where: { $0.gateway }) {
                LabeledContent("网关", value: gateway.ip + " · " + gateway.pathLabel)
            } else { LabeledContent("网关", value: "等待网络状态") }
            LabeledContent("接收 / 发送", value: "\(dataSize(data.rx))/s · \(dataSize(data.tx))/s")
            LabeledContent("累计流量", value: "\(dataSize(data.total_rx)) · \(dataSize(data.total_tx))")
            if !data.peers.isEmpty {
                DisclosureGroup("对端路径 · 已握手 \(data.peers.filter(\.reachable).count) / \(data.peers.count)") {
                    ForEach(data.peers, id: \.id) { peer in
                        LabeledContent(peer.ip, value: peer.pathLabel)
                    }
                }
            }
        }
        .monospacedDigit()
    }
}
