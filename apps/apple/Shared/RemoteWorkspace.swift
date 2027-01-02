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

// Overlay selection is local presentation state. Session/media lifetimes remain
// in ClientModel, including while a keyboard or a system file picker is shown.
struct RemoteSessionView: View {
    @ObservedObject var model: ClientModel
    let upload: () -> Void
    private enum Panel { case controls, keyboard }
    @State private var panel: Panel?
    @State private var actionsVisible = true
    @State private var confirmingEnd = false
    @State private var showingGestureHelp = false
    @AppStorage("remote.trackpad") private var trackpad = false
    @AppStorage("remote.pointerSensitivity") private var pointerSensitivity = 1.0
    @AppStorage("remote.scrollSensitivity") private var scrollSensitivity = 1.0
    @State private var zoom: CGFloat = 1
    private var input: Bool { model.remoteCapabilities & ClientContract.input != 0 }

    var body: some View {
        ZStack {
            // Only the video ignores the keyboard safe area; panels remain
            // above it and inside the device's notch/home-indicator insets.
            stage.ignoresSafeArea(.keyboard)
            GeometryReader { proxy in
                let side = proxy.size.width >= 700 || proxy.size.width > proxy.size.height * 1.3
                if panel != .keyboard {
                    if actionsVisible || panel != nil || model.viewerEnded || model.remoteCapabilities == 0 {
                        header(compact: proxy.size.width < 420).frame(maxWidth: .infinity, alignment: .top).padding(8)
                    } else {
                        Button {
                            model.releaseInput()
                            actionsVisible = true
                        } label: {
                            Label("显示工具", systemImage: "line.3.horizontal")
                                .frame(minWidth: 44, minHeight: 44).padding(.horizontal, 12)
                        }
                        .background(.regularMaterial, in: Capsule())
                        .padding(8).frame(maxWidth: .infinity, alignment: .topTrailing)
                    }
                }
                if !model.viewerEnded, panel == .controls {
                    RemoteControlCenter(model: model, trackpad: $trackpad,
                        pointerSensitivity: $pointerSensitivity, scrollSensitivity: $scrollSensitivity, zoom: $zoom,
                        upload: upload, onKeyboard: { open(.keyboard) }, onFit: fit,
                        onEnd: { model.releaseInput(); confirmingEnd = true })
                        .frame(width: side ? min(360, proxy.size.width * 0.52) : nil)
                        .frame(maxHeight: max(80, side ? proxy.size.height - 80 : proxy.size.height * 0.72))
                        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 20))
                        .padding(.top, 64).padding(.horizontal, 8).padding(.bottom, 8)
                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: side ? .trailing : .bottom)
                }
                if !model.viewerEnded, panel == .keyboard {
                    RemoteKeyboardPanel(model: model) { open(nil) }
                        .frame(maxWidth: 760, maxHeight: max(80, proxy.size.height - 16))
                        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 20))
                        .padding(8).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottom)
                }
                if !model.viewerEnded, panel == nil, actionsVisible {
                    let message = model.inputFailure.isEmpty ? model.viewerMessage : model.inputFailure
                    if !message.isEmpty {
                        Text(message).font(.caption).lineLimit(2).foregroundStyle(.white)
                            .padding(8).background(.black.opacity(0.7), in: RoundedRectangle(cornerRadius: 8))
                            .allowsHitTesting(false)
                            .frame(maxWidth: 760)
                            .padding(.leading, 8).padding(.trailing, side ? 144 : 8).padding(.bottom, side ? 8 : 64)
                            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottom)
                    }
                    RemoteSessionActions(model: model, trackpad: $trackpad, onKeyboard: { open(.keyboard) }, onFit: fit,
                        onHelp: { model.releaseInput(); showingGestureHelp = true }, vertical: side)
                        .frame(maxWidth: side ? 136 : 760, maxHeight: side ? max(48, proxy.size.height - 80) : nil)
                        .background(.regularMaterial, in: Capsule())
                        .padding(8)
                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: side ? .trailing : .bottom)
                }
            }
        }
        .background(RemotePalette.stage)
        .onChange(of: trackpad) { _, _ in model.releaseInput() }
        .onChange(of: model.inputReady) { _, ready in if !ready && panel == .keyboard { open(nil) } }
        .onChange(of: model.viewerEnded) { _, ended in
            if ended { panel = nil; confirmingEnd = false; showingGestureHelp = false }
        }
        .onDisappear { model.releaseInput() }
        .alert("操作指南 · " + (trackpad ? "触控板" : "直接触控"), isPresented: $showingGestureHelp) {
            Button("知道了", role: .cancel) {}
        } message: {
            Text(remoteGestureHelp(trackpad: trackpad, input: input) +
                "\n\n可隐藏工具以完整查看画面；点击右上角“显示工具”恢复。外接键鼠按远程电脑的系统布局使用。")
        }
        .confirmationDialog("结束观看？", isPresented: $confirmingEnd, titleVisibility: .visible) {
            Button("结束观看", role: .destructive) { model.stopViewer() }
            Button("继续观看", role: .cancel) {}
        } message: { Text("远程连接和正在进行的文件传输将停止，已下载的文件会保留。") }
    }

    private func open(_ value: Panel?) { model.releaseInput(); panel = value }
    private func fit() { model.releaseInput(); zoom = 1 }

    private func header(compact: Bool) -> some View {
        HStack(spacing: compact ? 6 : 12) {
            Label(status, systemImage: "display").font(.subheadline).lineLimit(1).minimumScaleFactor(0.85)
            if model.viewerEnded {
                Button("返回设备") { model.stopViewer() }
            } else {
                let toggleLabel = actionsVisible ? "隐藏工具" : "显示工具"
                let controlLabel = panel == .controls ? "完成" : "控制中心"
                Button(compact ? (actionsVisible ? "隐藏" : "显示") : toggleLabel) {
                    open(nil)
                    actionsVisible.toggle()
                }
                .frame(minWidth: 44, minHeight: 44).accessibilityLabel(Text(toggleLabel))
                Button(compact && panel != .controls ? "控制" : controlLabel) { open(panel == .controls ? nil : .controls) }
                    .frame(minWidth: 44, minHeight: 44).accessibilityLabel(Text(controlLabel))
                Button("结束", role: .destructive) {
                    model.releaseInput()
                    confirmingEnd = true
                }.frame(minWidth: 44, minHeight: 44).accessibilityLabel("结束观看")
            }
        }.padding(.horizontal, 12).frame(minHeight: 44)
            .background(.regularMaterial, in: Capsule())
    }

    private var status: String {
        if model.viewerEnded { return "远程会话已停止" }
        if model.remoteCapabilities == 0 { return "连接中" }
        if model.targetDisplay != nil { return "正在切换屏幕 · 键鼠已暂停" }
        if !model.hasFrame { return "等待首帧" }
        if !model.inputFailure.isEmpty { return "部分输入未生效" }
        if model.rightClickPending { return "轻点画面发送右键" }
        if !input { return "仅观看 · 未授权键鼠" }
        if panel != nil || confirmingEnd || showingGestureHelp { return "画面输入已暂停" }
        let feedback = model.inputConfirmed ? "已收到回执" : "键鼠已授权"
        return feedback + (trackpad ? " · 触控板" : " · 直接触控")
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
                ScreenView(viewer: model.viewer, pictureSize: model.remotePictureSize,
                    input: model.inputReady && panel == nil && !confirmingEnd && !showingGestureHelp, trackpad: trackpad,
                    platform: model.keyboardPlatform, rightClickPending: $model.rightClickPending,
                           pointerSensitivity: pointerSensitivity, scrollSensitivity: scrollSensitivity, zoom: $zoom)
            }
            if !model.viewerEnded && (!model.hasFrame || model.targetDisplay != nil) {
                VStack(spacing: 12) {
                    ProgressView().tint(.white)
                    Text(model.targetDisplay != nil ? "正在切换屏幕" :
                         model.remoteCapabilities == 0 ? model.viewerMessage : "已连接，正在等待首帧")
                        .font(.headline)
                }.foregroundStyle(.white.opacity(0.8)).allowsHitTesting(false)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(RemotePalette.stage)
    }

}
