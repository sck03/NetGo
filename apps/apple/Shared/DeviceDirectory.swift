import SwiftUI

struct DeviceDirectory: View {
    @Bindable var directory: HostDirectory
    let peers: [PeerHealth]
    var wide = false
    let connect: (HostItem) -> Void

    var body: some View {
        RemoteCard("我的设备") {
            HStack {
                TextField("搜索名称、系统或编号", text: Binding(get: { directory.search }, set: directory.searchFor))
                    .textFieldStyle(.roundedBorder)
                    .textInputAutocapitalization(.never).autocorrectionDisabled()
                if !directory.search.isEmpty {
                    Button("清空", systemImage: "xmark.circle.fill") { directory.searchFor("") }.labelStyle(.iconOnly)
                }
                Button("刷新设备", systemImage: "arrow.clockwise") { directory.load() }
                    .labelStyle(.iconOnly).disabled(directory.loading)
            }
            Picker("设备范围", selection: $directory.filter) {
                ForEach(HostDirectory.Filter.allCases, id: \.self) { Text($0.rawValue).tag($0) }
            }.pickerStyle(.segmented)
            HStack {
                Text("已加载 \(directory.count) 台 · \(directory.readyCount) 台可连接")
                    .font(.footnote).foregroundStyle(.secondary)
                Spacer()
                Toggle("只看可连接", isOn: $directory.readyOnly).fixedSize()
            }
            let rows = directory.rows
            if !directory.error.isEmpty {
                Label(directory.error, systemImage: "exclamationmark.triangle")
                    .font(.footnote).foregroundStyle(.red).textSelection(.enabled)
                Button("重新加载") { directory.load() }
            } else if rows.isEmpty && !directory.loading {
                ContentUnavailableView("没有匹配的设备", systemImage: "desktopcomputer",
                    description: Text(directory.hasMore ? "可加载下一页或更改筛选。" : "试试其他关键词或检查设备授权。"))
            }
            HStack(alignment: .top, spacing: 16) {
                LazyVStack(alignment: .leading, spacing: 12) {
                ForEach(rows) { host in
                    row(host)
                    if !wide && directory.selection == host { details(host) }
                    Divider()
                }
                }.frame(maxWidth: .infinity)
                if wide, let selected = directory.selection ?? rows.first {
                    details(selected).frame(maxWidth: .infinity)
                }
            }
            if directory.loading { ProgressView("正在加载设备…") }
            if directory.hasMore {
                Button("加载更多设备") { directory.load(more: true) }.disabled(directory.loading)
            }
        }
        .onChange(of: wide && directory.selection == nil ? directory.rows.first : nil, initial: true) { _, host in
            if let host { directory.select(host) }
        }
    }

    private func row(_ host: HostItem) -> some View {
        HStack(spacing: 8) {
            Button {
                directory.select(!wide && directory.selection == host ? nil : host)
            } label: {
                HStack(spacing: 12) {
                    Image(systemName: "desktopcomputer").foregroundStyle(host.ready ? RemotePalette.accent : Color.secondary)
                    VStack(alignment: .leading, spacing: 4) {
                        Text(host.name).font(.headline).foregroundStyle(.primary)
                        Text(host.stateLabel + " · " + host.policyLabel).font(.footnote).foregroundStyle(.secondary)
                    }
                    Spacer()
                    if wide {
                        if directory.selection == host { Image(systemName: "checkmark.circle.fill").foregroundStyle(RemotePalette.accent) }
                    } else {
                        Image(systemName: directory.selection == host ? "chevron.up" : "chevron.down")
                            .font(.caption).foregroundStyle(.secondary)
                    }
                }
                .multilineTextAlignment(.leading).frame(minHeight: 44).contentShape(Rectangle())
            }.buttonStyle(.plain)
                .accessibilityAddTraits(directory.selection == host ? .isSelected : [])
            let favorite = directory.favorites.contains(host.id)
            Button {
                directory.toggleFavorite(host)
            } label: {
                Image(systemName: favorite ? "star.fill" : "star").frame(width: 44, height: 44)
            }.accessibilityLabel(favorite ? "取消收藏" : "收藏设备")
        }
    }

    private func details(_ host: HostItem) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(host.name).font(.headline)
            Text(host.stateLabel + " · " + host.policyLabel).font(.footnote).foregroundStyle(.secondary)
            Button { connect(host) } label: {
                Label("连接此电脑", systemImage: "arrow.right").frame(maxWidth: .infinity)
            }
            .buttonStyle(.borderedProminent).controlSize(.large)
            .disabled(!host.ready || directory.loading || !directory.error.isEmpty)
            if host.ready {
                ViewerPermissions(mask: $directory.permissions, available: UInt32(host.capabilities))
            }
            DisclosureGroup("设备与连接详情") {
                Group {
                    LabeledContent("设备 ID", value: host.id).textSelection(.enabled)
                    if !host.platform.isEmpty { LabeledContent("平台", value: host.platform) }
                    LabeledContent("共享范围", value: host.scopeLabel)
                    LabeledContent("最后在线", value: host.lastSeenLabel)
                    LabeledContent("授权", value: host.expiration)
                    if let peer = peers.first(where: { $0.id == host.id }) {
                        LabeledContent("路径", value: peer.ip + " · " + peer.pathLabel)
                    }
                }
                .font(.footnote).padding(.top, 8)
            }
        }
        .padding(12).background(RemotePalette.canvas, in: RoundedRectangle(cornerRadius: 12))
    }
}
