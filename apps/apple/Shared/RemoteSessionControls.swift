import SwiftUI

struct RemoteSessionActions: View {
    @ObservedObject var model: ClientModel
    @Binding var trackpad: Bool
    let onKeyboard: () -> Void
    let onFit: () -> Void
    let onHelp: () -> Void
    var vertical = false

    var body: some View {
        ScrollView(vertical ? .vertical : .horizontal, showsIndicators: false) {
            if vertical {
                VStack(spacing: 8) { actions }.padding(8)
            } else {
                HStack(spacing: 16) { actions }.padding(.horizontal, 16)
            }
        }.fixedSize(horizontal: false, vertical: !vertical)
    }

    @ViewBuilder private var actions: some View {
        if model.remoteCapabilities & ClientContract.input != 0 {
            Button("键盘", action: onKeyboard).frame(minHeight: 44).disabled(!model.inputReady)
            Button(trackpad ? "触控板" : "直接触控") {
                model.releaseInput()
                trackpad.toggle()
            }.frame(minHeight: 44)
                .accessibilityLabel("切换操控模式")
                .accessibilityValue(trackpad ? "触控板" : "直接触控")
                .accessibilityHint(trackpad ? "切换到直接触控" : "切换到触控板")
            Button(model.rightClickPending ? "取消右键" : "右键") {
                if trackpad {
                    model.clickAtPointer(2)
                } else {
                    let arm = !model.rightClickPending
                    model.releaseInput()
                    model.rightClickPending = arm
                }
            }.frame(minWidth: 44, minHeight: 44).disabled(!model.inputReady)
        }
        if model.remoteCapabilities & ClientContract.input != 0, let picture = model.picture,
           picture.canSwitchDisplay, picture.displays.count > 1,
           let current = picture.displays.firstIndex(where: { $0.id == picture.display }) {
            Button("切屏 \(current + 1)/\(picture.displays.count)") {
                model.configurePicture(display: picture.displays[(current + 1) % picture.displays.count].id)
            }.frame(minHeight: 44).disabled(model.picturePending || !model.inputReady)
        }
        Button("适应屏幕", action: onFit).frame(minHeight: 44)
        if model.remoteCapabilities & ClientContract.audio != 0 {
            Button(model.audioUnavailable ? "重试声音" : (model.muted ? "取消静音" : "静音"),
                   action: model.toggleSound).frame(minWidth: 44, minHeight: 44)
        }
        if model.remoteCapabilities & ClientContract.input != 0 {
            ForEach(model.keyboardPlatform.quickActions.indices, id: \.self) { index in
                let shortcut = model.keyboardPlatform.quickActions[index]
                Button(shortcut.title.components(separatedBy: " · ")[0]) {
                    model.releaseInput()
                    if !model.viewer.key(shortcut.codes) { model.viewerMessage = "快捷键尚未发送，请重试" }
                }.frame(minHeight: 44).disabled(!model.inputReady)
            }
        }
        Button("操作指南", action: onHelp).frame(minHeight: 44)
    }
}

struct RemoteKeyboardPanel: View {
    @ObservedObject var model: ClientModel
    let onDismiss: () -> Void
    private var input: Bool { model.inputReady }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 8) {
                HStack {
                    Text("远程键盘").font(.headline)
                    Spacer()
                    Button("完成", action: onDismiss).frame(minHeight: 44)
                }
                Text("文字编辑后点“发送”；下方按键和快捷键立即生效。")
                    .font(.caption).foregroundStyle(.secondary)
                if !model.inputFailure.isEmpty {
                    Text(model.inputFailure).font(.caption).foregroundStyle(.red)
                }
                if !model.viewerMessage.isEmpty {
                    Text(model.viewerMessage).font(.caption).foregroundStyle(.secondary)
                }
                RemoteTextField(input: model.textInput, viewer: model.viewer, enabled: input)
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 16) {
                        ForEach(RemoteKeys.navigation.indices, id: \.self) { index in
                            let shortcut = RemoteKeys.navigation[index]
                            Button(shortcut.title) {
                                if !model.viewer.key(shortcut.codes) { model.viewerMessage = "操作尚未发送，请重试" }
                            }.frame(minHeight: 44).disabled(!input)
                        }
                    }
                }
                RemoteKeyboardTools(model: model).disabled(!input)
            }.padding(12)
        }
        .onDisappear { model.releaseInput() }
    }
}

struct RemoteControlCenter: View {
    @ObservedObject var model: ClientModel
    @Binding var trackpad: Bool
    @Binding var pointerSensitivity: Double
    @Binding var scrollSensitivity: Double
    @Binding var zoom: CGFloat
    let upload: () -> Void
    let onKeyboard: () -> Void
    let onFit: () -> Void
    let onEnd: () -> Void
    private enum Tool: String, CaseIterable { case keyboard = "键鼠", clipboard = "剪贴板", files = "文件" }
    @State private var tool = Tool.keyboard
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
    private func speed(_ value: Double) -> Double { value.isFinite ? min(2, max(0.5, value)) : 1 }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                HStack {
                    Text("控制中心").font(.headline)
                    Spacer()
                    Button(model.remoteCapabilities == 0 ? "取消连接" : "结束观看", role: .destructive, action: onEnd)
                }
                Text("控制中心打开时暂停画面键鼠输入；点“完成”返回操控。")
                    .font(.caption).foregroundStyle(.secondary)
                if !model.inputFailure.isEmpty {
                    Text(model.inputFailure).font(.caption).foregroundStyle(.red)
                }
                if !model.viewerMessage.isEmpty {
                    Text(model.viewerMessage).font(.caption).foregroundStyle(.secondary)
                }
                RemotePictureSettings(model: model)
                if !model.videoStats.isEmpty { Text(model.videoStats).font(.caption).monospacedDigit() }
                HStack {
                    Text("画面比例 \(Int(zoom * 100))%")
                    Spacer()
                    Button("适应屏幕", action: onFit)
                }
                Slider(value: $zoom, in: 1...4)
                if input {
                    Picker("操控模式", selection: $trackpad) {
                        Text("直接触控").tag(false)
                        Text("触控板").tag(true)
                    }.pickerStyle(.segmented)
                    DisclosureGroup("操控设置") {
                        Text("触控板指针速度 \(Int(speed(pointerSensitivity) * 100))%").font(.caption)
                        Slider(value: Binding(get: { speed(pointerSensitivity) }, set: { pointerSensitivity = $0 }), in: 0.5...2)
                        Text("滚轮速度 \(Int(speed(scrollSensitivity) * 100))%").font(.caption)
                        Slider(value: Binding(get: { speed(scrollSensitivity) }, set: { scrollSensitivity = $0 }), in: 0.5...2)
                        Button("恢复默认速度") { pointerSensitivity = 1; scrollSensitivity = 1 }
                    }
                }
                Text(remoteGestureHelp(trackpad: trackpad, input: input)).font(.caption).foregroundStyle(.secondary)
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
        .onChange(of: tool) { _, _ in model.releaseInput() }
    }

    @ViewBuilder private var tools: some View {
        switch selectedTool {
        case .keyboard:
            Button("打开远程键盘", action: onKeyboard).buttonStyle(.borderedProminent).disabled(!model.inputReady)
            RemoteKeyboardTools(model: model).disabled(!model.inputReady)
        case .clipboard:
            VStack(alignment: .leading, spacing: 12) {
                Button("发送本机剪贴板") { model.sendClipboard() }
                Button("获取远端剪贴板") { model.viewer.command(["action": "clipboard.get"]) }
            }
        case .files:
            TransferTools(model: model, queue: model.queue, upload: upload)
        }
    }
}
