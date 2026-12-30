import Foundation
import UIKit

extension ClientModel {
    func bindViewer() {
        viewer.ended = { [weak self] reason in
            guard let self, self.viewing else { return }
            self.viewerEnded = true
            self.viewingHost = nil
            self.textInput.interrupt()
            self.updatePermissions(0)
            self.viewerMessage = reason
        }
        viewer.changed = { [weak self] text in self?.viewerMessage = text }
        textInput.changed = { [weak self] text in self?.viewerMessage = text }
        viewer.event = { [weak self] value, session, current in
            self?.exchangeEvent(value, session: session, current: current)
        }
        viewer.drained = { [weak self] session in self?.queue.drain(session) }
        viewer.permissionsChanged = { [weak self] bits in self?.updatePermissions(bits) }
        viewer.pictureChanged = { [weak self] size in self?.remotePictureSize = size }
    }

    private func updatePermissions(_ bits: UInt32) {
        if bits & ClientContract.view != 0, let viewingHost {
            directory.visited(viewingHost)
            self.viewingHost = nil
        }
        transfers.update(bits)
        if bits & ClientContract.download == 0 { queue.clearFiles() }
        if bits & ClientContract.view == 0 {
            videoStats = ""; picture = nil; picturePending = false; remotePictureSize = .zero
        }
        if bits & ClientContract.input == 0 { textInput.interrupt() }
    }
    private func beginViewing(_ target: ViewerTarget) {
        updatePermissions(0)
        viewerTarget = target
        keyboardPlatform = target.platform
        viewerSource = target.source
        viewerEnded = false
        viewingHost = target.source == .site ? target.host : nil
        viewerMessage = "正在连接…"
        viewer.control = target.control
        queue.begin(viewer.start(site: target.site, host: target.host,
                                 requestedCapabilities: target.permissions, direct: target.direct))
    }
    func viewDirect(_ invitation: String) {
        let value = invitation.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !viewing, directDevice.destination(value) != nil else {
            message = "请粘贴完整直连邀请"; return
        }
        beginViewing(.init(source: .direct, site: "", host: value, permissions: directRequest, control: nil, direct: directDevice))
        directRequest = ClientContract.all
    }
    func stopViewer() {
        guard viewing else { return }
        viewerSource = nil
        viewerTarget = nil
        viewerEnded = false
        viewingHost = nil
        viewerMessage = "已结束观看"
        textInput.interrupt()
        viewer.stop()
        updatePermissions(0)
    }

    func stopRemote() {
        if viewerSource == .site { stopViewer() }
    }

    func suspendViewer() {
        guard viewing, !viewerEnded else { return }
        viewer.input(["type": "release"])
        textInput.interrupt()
        viewerEnded = true
        viewingHost = nil
        viewer.stop()
        updatePermissions(0)
        viewerMessage = "应用已进入后台或锁屏，已停止远控以保护隐私并释放资源。返回前台后可重新连接。"
    }

    func reconnectViewer() {
        guard viewerEnded, let target = viewerTarget else { return }
        if target.source == .site {
            guard target.site == selected, remoteReady, let request = remoteRequest else {
                viewerMessage = "请先恢复站点网络，再重新连接。"
                return
            }
            beginViewing(.init(source: .site, site: target.site, host: target.host,
                               permissions: target.permissions, control: request, direct: nil, platform: keyboardPlatform))
        } else {
            var retry = target
            retry.platform = keyboardPlatform
            beginViewing(retry)
        }
    }

    func setRemoteVisible(_ visible: Bool) {
        if !visible {
            viewer.input(["type": "release"])
            textInput.interrupt()
        }
        viewer.media.setPresenting(visible)
    }

    func view(_ host: HostItem) {
        guard !viewing, host.ready, remoteReady, host == directory.selection,
              !directory.loading, directory.error.isEmpty, let request = remoteRequest else { return }
        let permissions = directory.permissions & UInt32(host.capabilities)
        directory.select(nil)
        beginViewing(.init(source: .site, site: selected, host: host.id, permissions: permissions, control: request,
                           direct: nil, platform: RemotePlatform(name: host.platform)))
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
