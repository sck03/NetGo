import SwiftUI
#if os(macOS)
import AppKit
#else
import UIKit
#endif

enum RemotePalette {
    static let accent = Color(red: 37 / 255, green: 99 / 255, blue: 235 / 255)
    static let stage = Color(red: 17 / 255, green: 24 / 255, blue: 39 / 255)
#if os(macOS)
    static let canvas = Color(nsColor: .windowBackgroundColor)
    static let surface = Color(nsColor: .controlBackgroundColor)
#else
    static let canvas = Color(uiColor: .systemGroupedBackground)
    static let surface = Color(uiColor: .secondarySystemGroupedBackground)
#endif
}

struct RemoteCard<Content: View>: View {
    let title: String
    let subtitle: String
    let content: Content
    init(_ title: String, subtitle: String = "", @ViewBuilder content: () -> Content) {
        self.title = title; self.subtitle = subtitle; self.content = content()
    }
    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text(title).font(.headline)
            if !subtitle.isEmpty { Text(subtitle).font(.caption).foregroundStyle(.secondary) }
            content
        }
        .padding(18).frame(maxWidth: .infinity, alignment: .leading)
        .background(RemotePalette.surface, in: RoundedRectangle(cornerRadius: 18))
        .overlay(RoundedRectangle(cornerRadius: 18).stroke(Color.secondary.opacity(0.15), lineWidth: 1))
    }
}

// Presentation owns its selected tool only. Session, input and transfer lifetimes stay in ClientModel.
struct RemoteSessionView: View {
    @ObservedObject var model: ClientModel
    let stageHeight: CGFloat
    let upload: () -> Void
    private enum Tool: String, CaseIterable { case keyboard = "键鼠", clipboard = "剪贴板", files = "文件" }
    @State private var tool = Tool.keyboard
    var body: some View {
        RemoteCard("远程会话") {
            HStack {
                Label(model.remoteCapabilities == 0 ? "尚未连接" : model.remoteCapabilities == 1 ? "仅观看" : "已连接", systemImage: "display")
                    .font(.subheadline).foregroundStyle(.secondary)
                Spacer()
                Button("结束观看", role: .destructive) { model.stopViewer() }
            }
            ZStack {
                ScreenView(viewer: model.viewer)
                if model.remoteCapabilities == 0 {
                    VStack(spacing: 12) {
                        Image(systemName: "desktopcomputer").font(.system(size: 36))
                        Text("尚未连接远程桌面").font(.headline)
                        Text("连接设备后，画面会自动适应窗口").font(.caption)
                    }.foregroundStyle(.white.opacity(0.8)).allowsHitTesting(false)
                }
            }
            .frame(height: stageHeight).background(RemotePalette.stage)
            .clipShape(RoundedRectangle(cornerRadius: 12))
            if !model.videoStats.isEmpty { Text(model.videoStats).font(.caption).monospacedDigit().foregroundStyle(.secondary) }
            if !model.message.isEmpty { Text(model.message).font(.caption).foregroundStyle(.secondary).textSelection(.enabled) }
            Picker("会话工具", selection: $tool) { ForEach(Tool.allCases, id: \.self) { Text($0.rawValue).tag($0) } }
                .pickerStyle(.segmented)
            tools
        }
    }
    @ViewBuilder private var tools: some View {
        switch tool {
        case .keyboard:
            VStack(alignment: .leading, spacing: 12) {
                if model.remoteCapabilities & 2 == 0 { Text("本次为仅观看，连接前可选择键鼠权限。").font(.caption).foregroundStyle(.secondary) }
                HStack { RemoteTextField(input: model.textInput, viewer: model.viewer, enabled: model.remoteCapabilities & 2 != 0) }
                Text("每次最多 \(RemoteViewer.textLimit) UTF-8 字节，超限请分段发送").font(.caption).foregroundStyle(.secondary)
                HStack {
                    Button("退格") { if !model.viewer.key(8) { model.message = "按键尚未发送，请重试" } }
                    Button("回车") { if !model.viewer.key(13) { model.message = "按键尚未发送，请重试" } }
#if os(iOS)
                    Menu("鼠标") {
                        Button("右键") { mouseButton(2) }
                        Button("中键") { mouseButton(3) }
                        Button("向上滚动") { model.viewer.input(["type": "wheel", "delta": 120]) }
                        Button("向下滚动") { model.viewer.input(["type": "wheel", "delta": -120]) }
                    }
#endif
                }.disabled(model.remoteCapabilities & 2 == 0)
            }
        case .clipboard:
            VStack(alignment: .leading, spacing: 12) {
                Button("发送本机剪贴板") { model.sendClipboard() }.disabled(model.remoteCapabilities & 8 == 0)
                Button("获取远端剪贴板") { model.viewer.command(["action": "clipboard.get"]) }.disabled(model.remoteCapabilities & 8 == 0)
            }
        case .files:
            VStack(alignment: .leading, spacing: 12) {
                Button("上传文件", action: upload).disabled(model.remoteCapabilities & 16 == 0)
                Menu("下载文件") {
                    let version = model.transfers.epoch
                    Button("刷新列表") { if model.transfers.allowsDownload(version) { model.viewer.command(["action": "file.list"]) } }
                    ForEach(model.transferFiles, id: \.self) { name in Button(name) { model.download(name, for: version) } }
                }.disabled(model.remoteCapabilities & 32 == 0)
                Button("取消传输") { model.cancelTransfer() }.disabled(model.remoteCapabilities == 0)
                RemoteDownloadsView(store: model.downloads)
            }
        }
    }
    private func mouseButton(_ button: Int) {
        if !model.viewer.input([["type": "button", "button": button, "down": true], ["type": "button", "button": button, "down": false]]) {
            model.message = "鼠标操作尚未发送，请重试"
        }
    }
}
