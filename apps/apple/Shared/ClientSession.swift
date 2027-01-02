import Foundation
import UIKit

extension ClientModel {
    func bindViewer() {
        viewer.input.ready = { [weak self] in self?.inputReady == true }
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
        viewer.firstFrame = { [weak self] source in
            guard let self, targetDisplay == nil || targetDisplay == source else { return }
            targetDisplay = nil
            hasFrame = true
        }
        viewer.audioUnavailable = { [weak self] in
            self?.audioUnavailable = true
            self?.viewerMessage = "音频设备不可用，继续显示画面"
        }
    }

    private func updatePermissions(_ bits: UInt32) {
        if bits & ClientContract.view != 0 {
            if let viewingHost {
                directory.visited(viewingHost)
                self.viewingHost = nil
            }
            if var target = viewerTarget {
                target.permissions &= bits
                viewerTarget = target
            }
        }
        let lostInput = remoteCapabilities & ClientContract.input != 0 && bits & ClientContract.view != 0
        transfers.update(bits)
        recordDirect()
        if bits & ClientContract.download == 0 { queue.clearFiles() }
        if bits & ClientContract.view == 0 {
            videoStats = ""; picture = nil; picturePending = false; remotePictureSize = .zero
            targetDisplay = nil; hasFrame = false
            muted = false; audioUnavailable = false
        }
        if bits & ClientContract.input == 0 {
            inputConfirmed = false
            inputFailure = ""
            if lostInput { viewerMessage = remoteAccessMessage("remote_input_revoked") }
            viewer.input.invalidatePointer()
            viewer.input.cancelGesture()
            rightClickPending = false
            textInput.interrupt()
        }
    }
    func recordDirect() {
        guard var target = viewerTarget, target.source == .direct, !viewerEnded,
              remoteCapabilities & ClientContract.view != 0 else { return }
        target.platform = keyboardPlatform
        viewerTarget = target
        let entry = DirectRequest(invite: target.host, permissions: target.permissions, platform: keyboardPlatform)
        if let recent = recentDirect.first, recent.invite == entry.invite,
           recent.permissions == entry.permissions, recent.platform == entry.platform { return }
        recentDirect = [entry] + recentDirect.filter { $0.invite != entry.invite }.prefix(4)
    }
    private func beginViewing(_ target: ViewerTarget, password: String = "") {
        updatePermissions(0)
        viewerTarget = target
        keyboardPlatform = target.platform
        viewerSource = target.source
        viewerEnded = false
        viewingHost = target.source == .site ? target.host : nil
        viewerMessage = remoteAccessMessage("remote_connecting")
        viewer.control = target.control
        queue.begin(viewer.start(site: target.site, host: target.host,
                                 requestedCapabilities: target.permissions, direct: target.direct, password: password))
    }
    func viewDirect(password: String) {
        let value = directDraft.invite
        guard !viewing, directDevice.destination(value) != nil else {
            message = "请粘贴完整直连邀请"; return
        }
        beginViewing(.init(source: .direct, site: "", host: value, permissions: directDraft.permissions,
                           control: nil, direct: directDevice, platform: directDraft.platform,
                           usedPassword: !password.isEmpty), password: password)
        directDraft = DirectRequest()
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
        releaseInput()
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
        } else if target.usedPassword {
            stopViewer()
            directDraft = DirectRequest(invite: target.host, permissions: target.permissions, platform: keyboardPlatform)
            viewerMessage = "请核对设备码并重新输入访问密码。"
        } else {
            var retry = target
            retry.platform = keyboardPlatform
            beginViewing(retry)
        }
    }

    func setRemoteVisible(_ visible: Bool) {
        guard remoteVisible != visible else { return }
        remoteVisible = visible
        if !visible {
            viewer.input.invalidatePointer()
            releaseInput()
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
        if action == "video.stats" {
            let recoveries = value["recoveries"] as? Int ?? 0
            videoStats = (value["summary"] as? String ?? "") + (recoveries > 0 ? " · 解码恢复 \(recoveries) 次" : "")
            return
        }
        if action == "session.input" {
            guard remoteCapabilities & ClientContract.input != 0,
                  let feedback = value["feedback"] as? [String: Any],
                  let failures = feedback["failures"] as? [String: String] else { return }
            inputConfirmed = feedback["confirmed"] as? Bool == true
            inputFailure = failures.sorted { $0.key < $1.key }.map {
                remoteAccessMessage("input_kind_" + $0.key) + " " + remoteAccessMessage($0.value)
            }.joined(separator: " · ")
            return
        }
        if action == "input" {
            if value["type"] as? String == "text", value["id"] != nil { textInput.receive(value) }
            return
        }
        if action == "session.configure", value["error"] != nil { picturePending = false; targetDisplay = nil }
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
            guard !text.isEmpty else { viewerMessage = "远端剪贴板没有文字"; return }
            UIPasteboard.general.string = text
            viewerMessage = "已复制远端剪贴板"
        } else if action == "clipboard.set" {
            viewerMessage = "剪贴板已发送"
        } else if remoteCapabilities & ClientContract.download != 0, action == "file.list" {
            queue.page(value)
        }
    }

    func releaseInput() {
        rightClickPending = false
        viewer.input.release()
    }

    func clickAtPointer(_ button: Int) {
        rightClickPending = false
        if !viewer.input.click(button) {
            viewerMessage = "点击未发送，请先在画面上移动指针或轻点定位"
        }
    }

    func scrollAtPointer(_ delta: Int) {
        rightClickPending = false
        if !viewer.input.wheel(delta) {
            viewerMessage = "滚动未发送，请先在画面上移动指针或轻点定位"
        }
    }

    func toggleSound() {
        guard remoteCapabilities & ClientContract.audio != 0 else { return }
        if audioUnavailable {
            muted = false
            audioUnavailable = false
            viewerMessage = "正在重试本机音频输出"
        } else {
            muted.toggle()
        }
        viewer.media.setMuted(muted)
    }

    func sendClipboard() {
        guard remoteCapabilities & ClientContract.clipboard != 0 else { return }
        guard let text = UIPasteboard.general.string, !text.isEmpty else {
            viewerMessage = "本机剪贴板没有可读取的文字"; return
        }
        guard !text.utf8.contains(0) else {
            viewerMessage = remoteAccessMessage("remote_clipboard_invalid"); return
        }
        guard text.utf8.count <= RemoteViewer.textLimit else {
            viewerMessage = remoteAccessMessage("remote_clipboard_too_large"); return
        }
        viewer.command(["action": "clipboard.set", "text": text])
    }

    func configurePicture(quality: Int? = nil, display: UInt64? = nil) {
        guard let picture, !picturePending, targetDisplay == nil, remoteCapabilities & ClientContract.view != 0 else { return }
        if let display {
            guard inputReady, picture.canSwitchDisplay, picture.display != display else { return }
            viewer.input.invalidatePointer()
            releaseInput()
            targetDisplay = display
        }
        var request: [String: Any] = ["action": "session.configure"]
        if let quality { request["quality"] = quality }
        if let display { request["display"] = display }
        picturePending = viewer.command(request)
        if !picturePending { targetDisplay = nil; viewerMessage = "画面设置尚未发送，请重试" }
    }
}
