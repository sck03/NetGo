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
        guard viewer.input.send(["type":"text", "text":text, "id":sequence]) else {
            changed?("文字尚未发送，连接或输入队列繁忙，请重试")
            return
        }
        submitted = text
        pending = true
        let id = sequence
        changed?("文字已排队，等待对方执行")
        timeout = Task { [weak self] in
            // Cover both bounded queues and the native acknowledgement deadline.
            do { try await Task.sleep(for: .seconds(30)) } catch { return }
            guard let self, self.pending, self.sequence == id else { return }
            self.reset()
            self.changed?("尚未收到输入结果；请检查远端后再重试，文字已保留")
        }
    }

    func receive(_ value: [String:Any]) {
        let matches = pending && (value["id"] as? NSNumber)?.uint64Value == sequence
        if value["id"] != nil && !matches { return }
        if matches, value["error"] != nil, text == submitted,
           let processed = value["processed"] as? Int,
           processed >= 0, processed <= submitted.unicodeScalars.count {
            text = String(String.UnicodeScalarView(submitted.unicodeScalars.dropFirst(processed)))
        }
        if let error = value["error"] as? String {
            changed?(error == "remote_input_unsupported"
                ? "对方键盘布局不支持这次输入；可尝试发送剪贴板"
                : matches && value["processed"] != nil
                    ? "输入已中断，已保留未完成文字；请检查远端后再重试"
                    : "输入已中断，可能已输入部分文字；请检查远端后再重试")
        } else if matches {
            if text == submitted { text = "" }
            changed?("文字已输入")
        }
        if matches { reset() }
    }

    func interrupt() {
        guard pending else { return }
        reset()
        changed?("输入已中断，文字已保留。请检查远端后再重试")
    }

    private func reset() { pending = false; submitted = ""; timeout?.cancel(); timeout = nil }
}

struct RemoteTextField: View {
    @ObservedObject var input: RemoteTextInput
    let viewer: RemoteViewer
    let enabled: Bool
    @FocusState private var focused: Bool
    var body: some View {
        HStack(alignment: .top) {
            TextField("输入文字", text: $input.text, axis: .vertical)
                .lineLimit(1...3).textFieldStyle(.roundedBorder).disabled(!enabled).focused($focused)
            Button(input.pending ? "等待…" : "发送") { input.send(viewer) }
                .buttonStyle(.borderedProminent)
                .disabled(!enabled || input.pending || input.text.isEmpty || input.text.utf8.count > RemoteViewer.textLimit)
        }
        .task { if enabled { focused = true } }
        .onDisappear { focused = false }
        if input.text.utf8.count > RemoteViewer.textLimit {
            Text("每次最多 \(RemoteViewer.textLimit) UTF-8 字节，请分段发送").font(.caption).foregroundStyle(.red)
        }
    }
}
