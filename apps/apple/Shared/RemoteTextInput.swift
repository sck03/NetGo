import Foundation
import SwiftUI

@MainActor final class RemoteTextInput: ObservableObject {
    @Published var text = ""
    @Published private(set) var pending = false
    var changed: ((String) -> Void)?
    private var sequence: UInt64 = 0
    private var submitted = ""
    private var timeout: Task<Void, Never>?

    func send(_ viewer: RemoteViewer) {
        guard !pending, !text.isEmpty else { return }
        sequence &+= 1
        guard viewer.input(["type":"text", "text":text, "id":sequence]) else {
            changed?("文字尚未发送，连接或输入队列繁忙，请重试")
            return
        }
        submitted = text
        pending = true
        let id = sequence
        changed?("文字已排队，等待对方执行")
        timeout = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(7)) } catch { return }
            guard let self, self.pending, self.sequence == id else { return }
            self.pending = false
            self.changed?("尚未收到输入结果；请检查远端后再重试，文字已保留")
        }
    }

    func receive(_ value: [String:Any]) {
        let matches = !submitted.isEmpty && (value["id"] as? NSNumber)?.uint64Value == sequence
        if matches { pending = false; timeout?.cancel(); timeout = nil }
        if let error = value["error"] as? String {
            changed?(error == "remote_input_unsupported"
                ? "对方键盘布局不支持这次输入；可尝试发送剪贴板"
                : "输入已中断，可能已输入部分文字；请检查远端后再重试")
        } else if matches {
            if text == submitted { text = "" }
            changed?("文字已输入")
        }
        if matches { submitted = "" }
    }

    func reset() { pending = false; timeout?.cancel(); timeout = nil }
}

struct RemoteTextField: View {
    @ObservedObject var input: RemoteTextInput
    let viewer: RemoteViewer
    let enabled: Bool
    var body: some View {
        TextField("发送文字", text: $input.text).textFieldStyle(.roundedBorder).disabled(!enabled)
        Button(input.pending ? "等待输入结果…" : "发送") { input.send(viewer) }
            .disabled(!enabled || input.pending || input.text.isEmpty || input.text.utf8.count > RemoteViewer.textLimit)
    }
}
