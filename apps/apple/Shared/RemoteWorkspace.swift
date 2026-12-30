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
    @State private var confirmingEnd = false
    @AppStorage("remote.trackpad") private var trackpad = false
    @AppStorage("remote.pointerSensitivity") private var pointerSensitivity = 1.0
    @AppStorage("remote.scrollSensitivity") private var scrollSensitivity = 1.0
    private func speed(_ value: Double) -> Double { value.isFinite ? min(2, max(0.5, value)) : 1 }
    @State private var zoom: CGFloat = 1
    private var input: Bool { model.remoteCapabilities & ClientContract.input != 0 }
    private var availableTools: [Tool] {
        Tool.allCases.filter { candidate in
            switch candidate {
            case .keyboard: return input
            case .clipboard: return model.remoteCapabilities & ClientContract.clipboard != 0
            case .files: return model.remoteCapabilities & (ClientContract.upload | ClientContract.download) != 0
            }
        }
    }
    private var selectedTool: Tool { availableTools.contains(tool) ? tool : availableTools.first ?? .keyboard }

    var body: some View {
        GeometryReader { proxy in
            let side = proxy.size.width >= 700 && proxy.size.width > proxy.size.height
            ZStack(alignment: .top) {
                stage
                HStack(spacing: 16) {
                    Label(status, systemImage: "display").font(.subheadline).lineLimit(1)
                    if model.viewerEnded {
                        Button("返回设备") { model.stopViewer() }
                    } else {
                        Button {
                            model.viewer.input(["type": "release"])
                            expanded.toggle()
                        } label: {
                            Label(expanded ? "收起控制中心" : "控制中心", systemImage: "slider.horizontal.3")
                        }
                    }
                }
                .padding(.horizontal, 16).frame(minHeight: 44)
                .background(.regularMaterial, in: Capsule()).padding(8)
                if expanded && !model.viewerEnded {
                    ScrollView {
                        VStack(alignment: .leading, spacing: 16) {
                            HStack {
                                Text("控制中心").font(.headline)
                                Spacer()
                                Button(model.remoteCapabilities == 0 ? "取消连接" : "结束观看", role: .destructive) {
                                    model.viewer.input(["type": "release"])
                                    confirmingEnd = true
                                }
                            }
                            RemotePictureSettings(model: model)
                            HStack {
                                Text("画面比例 \(Int(zoom * 100))%")
                                Spacer()
                                Button("适应屏幕") { model.viewer.input(["type": "release"]); zoom = 1 }
                            }
                            Slider(value: $zoom, in: 1...4)
                            if input {
                                Picker("操控模式", selection: $trackpad) {
                                    Text("直接触控").tag(false)
                                    Text("触控板").tag(true)
                                }.pickerStyle(.segmented)
                                Text(trackpad ? "单指移动，轻点单击，长按拖动。双指滚动，捏合缩放，放大后双指平移。" : "轻点定位，滑动拖动。双指滚动，捏合缩放，放大后双指平移。")
                                    .font(.caption).foregroundStyle(.secondary)
                                DisclosureGroup("操控设置") {
                                    Text("触控板指针速度 \(Int(speed(pointerSensitivity) * 100))%").font(.caption)
                                    Slider(value: Binding(get: { speed(pointerSensitivity) }, set: { pointerSensitivity = $0 }), in: 0.5...2)
                                    Text("滚轮速度 \(Int(speed(scrollSensitivity) * 100))%").font(.caption)
                                    Slider(value: Binding(get: { speed(scrollSensitivity) }, set: { scrollSensitivity = $0 }), in: 0.5...2)
                                    Button("恢复默认速度") { pointerSensitivity = 1; scrollSensitivity = 1 }
                                }
                            }
                            if !availableTools.isEmpty {
                                Picker("会话工具", selection: Binding(get: { selectedTool }, set: { tool = $0 })) {
                                    ForEach(availableTools, id: \.self) { Text($0.rawValue).tag($0) }
                                }.pickerStyle(.segmented)
                                tools
                            } else {
                                Text(model.remoteCapabilities == 0 ? "连接建立后可使用已授权工具" : "本次仅观看，可调整本地画面比例。")
                                    .font(.caption).foregroundStyle(.secondary)
                            }
                        }.padding(16)
                    }
                    .frame(width: side ? min(340, proxy.size.width * 0.48) : nil,
                           height: max(80, proxy.size.height - 120))
                    .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 20))
                    .padding(.top, 64).padding(.horizontal, 12)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: side ? .trailing : .bottom)
                    .padding(.bottom, 44)
                }
                if !model.viewerEnded {
                    VStack(alignment: .leading, spacing: 4) {
                        if zoom > 1 { Text("双指平移画面 · 捏合缩放") }
                        else if input && !expanded {
                            Text(trackpad ? "触控板 · 单指移动，轻点单击，双指滚动" : "直接触控 · 轻点定位，滑动拖动")
                        }
                        if !model.videoStats.isEmpty { Text(model.videoStats).monospacedDigit() }
                        if !model.viewerMessage.isEmpty { Text(model.viewerMessage).textSelection(.enabled) }
                    }.font(.caption).lineLimit(2).foregroundStyle(.white)
                        .padding(8).background(.black.opacity(0.6), in: RoundedRectangle(cornerRadius: 8))
                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomLeading).padding(8)
                        .allowsHitTesting(false)
                }
            }
        }
        .background(RemotePalette.stage)
        .onChange(of: tool) { _, _ in model.viewer.input(["type": "release"]) }
        .onChange(of: trackpad) { _, _ in model.viewer.input(["type": "release"]) }
        .onChange(of: model.viewerEnded) { _, ended in
            if ended { expanded = false; confirmingEnd = false }
        }
        .onDisappear { model.viewer.input(["type": "release"]) }
        .confirmationDialog("结束观看？", isPresented: $confirmingEnd, titleVisibility: .visible) {
            Button("结束观看", role: .destructive) { model.stopViewer() }
            Button("继续观看", role: .cancel) {}
        } message: { Text("远程连接和正在进行的文件传输将停止，已下载的文件会保留。") }
    }

    private var status: String {
        if model.viewerEnded { return "远程会话已停止" }
        if model.remoteCapabilities == 0 { return "连接中" }
        return model.remoteCapabilities == ClientContract.view ? "仅观看" : "已连接"
    }

    private var stage: some View {
        ZStack {
            if model.viewerEnded {
                VStack(spacing: 16) {
                    Text(model.viewerMessage.isEmpty ? "远程会话已结束，可以重新连接或返回设备列表。" : model.viewerMessage)
                        .font(.body).textSelection(.enabled)
                    Button("重新连接") { model.reconnectViewer() }.buttonStyle(.borderedProminent)
                    Button("返回设备列表") { model.stopViewer() }.buttonStyle(.bordered)
                }.padding(24).frame(maxWidth: 440).foregroundStyle(.white)
            } else {
                ScreenView(viewer: model.viewer, input: input && !expanded, trackpad: trackpad,
                           pointerSensitivity: pointerSensitivity, scrollSensitivity: scrollSensitivity, zoom: $zoom)
            }
            if !model.viewerEnded && model.remoteCapabilities == 0 {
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
        switch selectedTool {
        case .keyboard:
            RemoteKeyboardTools(model: model).disabled(!input)
        case .clipboard:
            VStack(alignment: .leading, spacing: 12) {
                Button("发送本机剪贴板") { model.sendClipboard() }.disabled(model.remoteCapabilities & ClientContract.clipboard == 0)
                Button("获取远端剪贴板") { model.viewer.command(["action": "clipboard.get"]) }.disabled(model.remoteCapabilities & ClientContract.clipboard == 0)
            }
        case .files:
            TransferTools(model: model, queue: model.queue, upload: upload)
        }
    }
}
