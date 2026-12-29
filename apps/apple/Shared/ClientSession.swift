import Foundation
import UIKit

extension ClientModel {
    func bindViewer() {
        viewer.ended = { [weak self] in self?.viewerSource = nil; self?.viewingHost = nil }
        viewer.changed = { [weak self] text in self?.viewerMessage = text }
        textInput.changed = { [weak self] text in self?.viewerMessage = text }
        viewer.event = { [weak self] value, session, current in
            self?.exchangeEvent(value, session: session, current: current)
        }
        viewer.drained = { [weak self] session in self?.queue.drain(session) }
        viewer.permissionsChanged = { [weak self] bits in self?.updatePermissions(bits) }
    }

    private func updatePermissions(_ bits: UInt32) {
        if bits & ClientContract.view != 0, let viewingHost {
            directory.visited(viewingHost)
            self.viewingHost = nil
        }
        transfers.update(bits)
        if bits & ClientContract.download == 0 { queue.clearFiles() }
        if bits & ClientContract.view == 0 { videoStats = ""; picture = nil; picturePending = false }
        if bits & ClientContract.input == 0 { textInput.interrupt() }
    }
    private func beginViewing(_ source: ViewerSource) {
        updatePermissions(0)
        viewerSource = source
        viewerMessage = "正在连接…"
    }
    func viewDirect(_ invitation: String) {
        let value = invitation.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !viewing, directDevice.destination(value) != nil else {
            message = "请粘贴完整直连邀请"; return
        }
        beginViewing(.direct)
        viewer.control = nil
        queue.begin(viewer.start(site: "", host: value, requestedCapabilities: directRequest, direct: directDevice))
        directRequest = ClientContract.view
    }
    func stopViewer() {
        guard viewing else { return }
        viewerSource = nil
        viewingHost = nil
        viewerMessage = "已结束观看"
        viewer.stop()
        updatePermissions(0)
    }

    func stopRemote() {
        if viewerSource == .site { stopViewer() }
    }

    func view(_ host: HostItem) {
        guard !viewing, host.ready, remoteReady, host == directory.selection,
              !directory.loading, directory.error.isEmpty, let request = remoteRequest else { return }
        let permissions = directory.permissions & UInt32(host.capabilities)
        directory.select(nil)
        beginViewing(.site)
        viewingHost = host.id
        viewer.control = request
        queue.begin(viewer.start(site: selected, host: host.id, requestedCapabilities: permissions))
    }

    private func exchangeEvent(_ value: [String: Any], session: UInt64, current: Bool) {
        let action = value["action"] as? String
        if action == "upload" || action == "download" {
            queue.receive(value, for: session)
            return
        }
        guard current else { return }
        if action == "video.stats" { videoStats = value["summary"] as? String ?? ""; return }
        if action == "input" { textInput.receive(value); return }
        if action == "session.configure", value["error"] != nil { picturePending = false }
        if action == "session.settings", value["error"] == nil {
            if let data = try? JSONSerialization.data(withJSONObject: value),
               let settings = try? JSONDecoder().decode(RemotePicture.self, from: data) {
                picture = settings
                picturePending = false
            }
            return
        }
        if let error = value["error"] as? String {
            viewerMessage = remoteAccessMessage(error)
        } else if remoteCapabilities & ClientContract.clipboard != 0, action == "clipboard.get",
                  let text = value["text"] as? String {
            UIPasteboard.general.string = text
            viewerMessage = "已复制远端剪贴板"
        } else if remoteCapabilities & ClientContract.download != 0, action == "file.list" {
            queue.page(value)
        }
    }

    func sendClipboard() {
        guard remoteCapabilities & ClientContract.clipboard != 0 else { return }
        viewer.command(["action": "clipboard.set", "text": UIPasteboard.general.string ?? ""])
    }

    func configurePicture(quality: Int? = nil, display: UInt64? = nil) {
        guard let picture, !picturePending, remoteCapabilities & ClientContract.view != 0,
              display == nil || picture.canSwitchDisplay else { return }
        viewer.input(["type": "release"])
        var request: [String: Any] = ["action": "session.configure"]
        if let quality { request["quality"] = quality }
        if let display { request["display"] = display }
        picturePending = viewer.command(request)
        if !picturePending { viewerMessage = "画面设置尚未发送，请重试" }
    }
}
