import SwiftUI

struct RemoteKeyboardTools: View {
    @ObservedObject var model: ClientModel

    var body: some View {
        let shortcuts = model.keyboardPlatform.shortcuts
        VStack(alignment: .leading, spacing: 12) {
            Picker("远端系统", selection: $model.keyboardPlatform) {
                ForEach(RemotePlatform.allCases, id: \.self) { Text($0.rawValue).tag($0) }
            }.pickerStyle(.segmented)
            ScrollView(.horizontal) {
                HStack {
                Button("松键") { model.releaseInput() }
                    Menu("按键与快捷键") {
                        ForEach(shortcuts.indices, id: \.self) { index in
                            let shortcut = shortcuts[index]
                            Button(shortcut.title) { submit(model.viewer.key(shortcut.codes)) }
                        }
                    }
                    Menu("鼠标") {
                        Button("右键") { click(2) }
                        Button("中键") { click(3) }
                        Button("向上滚动") { submit(model.viewer.input.send(["type": "wheel", "delta": 120])) }
                        Button("向下滚动") { submit(model.viewer.input.send(["type": "wheel", "delta": -120])) }
                    }
                }
            }
        }
        .onChange(of: model.keyboardPlatform) { _, _ in
            model.releaseInput()
            model.recordDirect()
        }
    }

    private func click(_ button: Int) {
        submit(model.viewer.input.send([["type": "button", "button": button, "down": true],
                                   ["type": "button", "button": button, "down": false]]))
    }

    private func submit(_ accepted: Bool) {
        if !accepted { model.viewerMessage = "操作尚未发送，请重试" }
    }
}
