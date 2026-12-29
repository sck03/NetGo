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
    let upload: () -> Void
    private enum Tool: String, CaseIterable { case keyboard = "键鼠", clipboard = "剪贴板", files = "文件" }
    @State private var tool = Tool.keyboard
    @State private var expanded = false
    @State private var trackpad = false
    @State private var zoom: CGFloat = 1
    private var input: Bool { model.remoteCapabilities & ClientContract.input != 0 }

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                Label(status, systemImage: "display")
                    .font(.subheadline).lineLimit(1)
                Spacer()
                if model.remoteCapabilities != 0 {
                    Menu {
                        Picker("画面比例", selection: $zoom) {
                            Text("适应窗口").tag(CGFloat(1))
                            Text("150%").tag(CGFloat(1.5))
                            Text("200%").tag(CGFloat(2))
                        }
                        if input { Toggle("触控板模式", isOn: $trackpad) }
                    } label: {
                        Image(systemName: zoom == 1 ? "magnifyingglass" : "minus.magnifyingglass")
                            .frame(minWidth: 40, minHeight: 44)
                    }.accessibilityLabel("缩放与触控方式")
                    Button {
                        model.viewer.input(["type": "release"])
                        expanded.toggle()
                    } label: { Label(expanded ? "收起" : "工具", systemImage: "slider.horizontal.3") }
                }
                Button(model.remoteCapabilities == 0 ? "取消" : "结束", role: .destructive) { model.stopViewer() }
            }
            .padding(.horizontal, 16).frame(minHeight: 48)
            GeometryReader { proxy in
                let side = proxy.size.width >= 700 && proxy.size.width > proxy.size.height
                let layout = side ? AnyLayout(HStackLayout(spacing: 0)) : AnyLayout(VStackLayout(spacing: 0))
                layout {
                    stage
                    if expanded && model.remoteCapabilities != 0 {
                        ScrollView {
                            VStack(alignment: .leading, spacing: 16) {
                                Picker("会话工具", selection: $tool) {
                                    ForEach(Tool.allCases, id: \.self) { Text($0.rawValue).tag($0) }
                                }.pickerStyle(.segmented)
                                tools
                            }.padding(16)
                        }
                        .frame(width: side ? 300 : nil, height: side ? nil : min(320, proxy.size.height * 0.48))
                        .background(RemotePalette.surface)
                    }
                }
            }
            VStack(alignment: .leading, spacing: 4) {
                if zoom > 1 { Text("双指平移画面") }
                else if trackpad && input { Text("触控板模式 · 单指移动，轻点单击，双指滚动") }
                if !model.videoStats.isEmpty { Text(model.videoStats).monospacedDigit() }
                if !model.viewerMessage.isEmpty { Text(model.viewerMessage).textSelection(.enabled) }
            }.font(.caption).lineLimit(2).foregroundStyle(.secondary)
                .padding(.horizontal, 16).padding(.vertical, 8).frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(RemotePalette.canvas)
        .onChange(of: tool) { _, _ in model.viewer.input(["type": "release"]) }
        .onDisappear { model.viewer.input(["type": "release"]) }
    }

    private var status: String {
        if model.remoteCapabilities == 0 { return "连接中" }
        return model.remoteCapabilities == ClientContract.view ? "仅观看" : "已连接"
    }

    private var stage: some View {
        ZStack {
            ScreenView(viewer: model.viewer, input: input, trackpad: trackpad, zoom: zoom)
            if model.remoteCapabilities == 0 {
                VStack(spacing: 12) {
                    ProgressView().tint(.white)
                    Text("正在等待远程画面").font(.headline)
                }.foregroundStyle(.white.opacity(0.8)).allowsHitTesting(false)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(RemotePalette.stage)
    }

    @ViewBuilder private var tools: some View {
        switch tool {
        case .keyboard:
            VStack(alignment: .leading, spacing: 12) {
                if model.remoteCapabilities & ClientContract.input == 0 { Text("未获得键鼠权限，连接前可申请。").font(.caption).foregroundStyle(.secondary) }
                HStack { RemoteTextField(input: model.textInput, viewer: model.viewer, enabled: model.remoteCapabilities & ClientContract.input != 0) }
                Text("每次最多 \(RemoteViewer.textLimit) UTF-8 字节，超限请分段发送").font(.caption).foregroundStyle(.secondary)
                HStack {
                    Button("松键") { model.viewer.input(["type": "release"]) }
                    Button("退格") { if !model.viewer.key(8) { model.viewerMessage = "按键尚未发送，请重试" } }
                    Button("回车") { if !model.viewer.key(13) { model.viewerMessage = "按键尚未发送，请重试" } }
                    Menu("鼠标") {
                        Button("右键") { mouseButton(2) }
                        Button("中键") { mouseButton(3) }
                        Button("向上滚动") { model.viewer.input(["type": "wheel", "delta": 120]) }
                        Button("向下滚动") { model.viewer.input(["type": "wheel", "delta": -120]) }
                    }
                }.disabled(model.remoteCapabilities & ClientContract.input == 0)
            }
        case .clipboard:
            VStack(alignment: .leading, spacing: 12) {
                Button("发送本机剪贴板") { model.sendClipboard() }.disabled(model.remoteCapabilities & ClientContract.clipboard == 0)
                Button("获取远端剪贴板") { model.viewer.command(["action": "clipboard.get"]) }.disabled(model.remoteCapabilities & ClientContract.clipboard == 0)
            }
        case .files:
            TransferTools(model: model, queue: model.queue, upload: upload)
        }
    }
    private func mouseButton(_ button: Int) {
        if !model.viewer.input([["type": "button", "button": button, "down": true], ["type": "button", "button": button, "down": false]]) {
            model.viewerMessage = "鼠标操作尚未发送，请重试"
        }
    }
}
