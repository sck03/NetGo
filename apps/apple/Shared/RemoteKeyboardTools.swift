import SwiftUI

struct RemoteKeyboardTools: View {
    @ObservedObject var model: ClientModel

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            RemoteTextField(input: model.textInput, viewer: model.viewer, enabled: true)
            Text("每次最多 \(RemoteViewer.textLimit) UTF-8 字节，超限请分段发送")
                .font(.caption).foregroundStyle(.secondary)
            ScrollView(.horizontal) {
                HStack {
                    Button("松键") { submit(model.viewer.input(["type": "release"])) }
                    Menu("按键与快捷键") {
                        ForEach(RemoteKeys.shortcuts.indices, id: \.self) { index in
                            let shortcut = RemoteKeys.shortcuts[index]
                            Button(shortcut.title) { submit(model.viewer.key(shortcut.codes)) }
                        }
                    }
                    Menu("鼠标") {
                        Button("右键") { click(2) }
                        Button("中键") { click(3) }
                        Button("向上滚动") { submit(model.viewer.input(["type": "wheel", "delta": 120])) }
                        Button("向下滚动") { submit(model.viewer.input(["type": "wheel", "delta": -120])) }
                    }
                }
            }
        }
    }

    private func click(_ button: Int) {
        submit(model.viewer.input([["type": "button", "button": button, "down": true],
                                   ["type": "button", "button": button, "down": false]]))
    }

    private func submit(_ accepted: Bool) {
        if !accepted { model.viewerMessage = "操作尚未发送，请重试" }
    }
}
