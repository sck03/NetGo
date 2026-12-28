import SwiftUI
import UIKit

enum RemotePalette {
    static let accent = Color(uiColor: UIColor { traits in
        traits.userInterfaceStyle == .dark
            ? UIColor(red: 100 / 255, green: 221 / 255, blue: 198 / 255, alpha: 1)
            : UIColor(red: 0, green: 105 / 255, blue: 92 / 255, alpha: 1)
    })
    static let stage = Color(red: 17 / 255, green: 24 / 255, blue: 39 / 255)
    static let canvas = Color(uiColor: .systemGroupedBackground)
    static let surface = Color(uiColor: .secondarySystemGroupedBackground)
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
                Label(model.remoteCapabilities == 0 ? "连接中" : model.remoteCapabilities == 1 ? "仅观看" : "已连接", systemImage: "display")
                    .font(.subheadline).foregroundStyle(.secondary)
                Spacer()
                Button(model.remoteCapabilities == 0 ? "取消连接" : "结束观看", role: .destructive) { model.stopViewer() }
            }
            ZStack {
                ScreenView(viewer: model.viewer)
                if model.remoteCapabilities == 0 {
                    VStack(spacing: 12) {
                        ProgressView().tint(.white)
                        Text("正在等待远程画面").font(.headline)
                    }.foregroundStyle(.white.opacity(0.8)).allowsHitTesting(false)
                }
            }
            .frame(height: stageHeight).background(RemotePalette.stage)
            .clipShape(RoundedRectangle(cornerRadius: 12))
            if !model.videoStats.isEmpty { Text(model.videoStats).font(.caption).monospacedDigit().foregroundStyle(.secondary) }
            if !model.viewerMessage.isEmpty { Text(model.viewerMessage).font(.caption).foregroundStyle(.secondary).textSelection(.enabled) }
            if model.remoteCapabilities != 0 {
                Picker("会话工具", selection: $tool) {
                    ForEach(Tool.allCases, id: \.self) { Text($0.rawValue).tag($0) }
                }.pickerStyle(.segmented)
                tools
            }
        }
    }
    @ViewBuilder private var tools: some View {
        switch tool {
        case .keyboard:
            VStack(alignment: .leading, spacing: 12) {
                if model.remoteCapabilities & 2 == 0 { Text("未获得键鼠权限，连接前可申请。").font(.caption).foregroundStyle(.secondary) }
                HStack { RemoteTextField(input: model.textInput, viewer: model.viewer, enabled: model.remoteCapabilities & 2 != 0) }
                Text("每次最多 \(RemoteViewer.textLimit) UTF-8 字节，超限请分段发送").font(.caption).foregroundStyle(.secondary)
                HStack {
                    Button("退格") { if !model.viewer.key(8) { model.viewerMessage = "按键尚未发送，请重试" } }
                    Button("回车") { if !model.viewer.key(13) { model.viewerMessage = "按键尚未发送，请重试" } }
                    Menu("鼠标") {
                        Button("右键") { mouseButton(2) }
                        Button("中键") { mouseButton(3) }
                        Button("向上滚动") { model.viewer.input(["type": "wheel", "delta": 120]) }
                        Button("向下滚动") { model.viewer.input(["type": "wheel", "delta": -120]) }
                    }
                }.disabled(model.remoteCapabilities & 2 == 0)
            }
        case .clipboard:
            VStack(alignment: .leading, spacing: 12) {
                Button("发送本机剪贴板") { model.sendClipboard() }.disabled(model.remoteCapabilities & 8 == 0)
                Button("获取远端剪贴板") { model.viewer.command(["action": "clipboard.get"]) }.disabled(model.remoteCapabilities & 8 == 0)
            }
        case .files:
            TransferTools(model: model, upload: upload)
        }
    }
    private func mouseButton(_ button: Int) {
        if !model.viewer.input([["type": "button", "button": button, "down": true], ["type": "button", "button": button, "down": false]]) {
            model.viewerMessage = "鼠标操作尚未发送，请重试"
        }
    }
}

struct TransferTools: View {
    @ObservedObject var model: ClientModel
    let upload: () -> Void
    var body: some View {
        Button("上传文件", action: upload).disabled(model.remoteCapabilities & 16 == 0)
        Menu("下载文件") {
            let version = model.transfers.epoch
            Button("刷新列表") { if model.transfers.allowsDownload(version) { model.viewer.command(["action": "file.list"]) } }
            ForEach(model.transferFiles, id: \.self) { name in Button(name) { model.download(name, for: version) } }
        }.disabled(model.remoteCapabilities & 32 == 0)
        Button("取消传输") { model.cancelTransfer() }.disabled(model.remoteCapabilities == 0)
    }
}
