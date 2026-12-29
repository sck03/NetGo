import Foundation

extension ClientModel {
    func setVisible(_ value: Bool) {
        timer?.invalidate()
        timer = nil
        guard value else {
            viewer.input(["type": "release"])
            textInput.interrupt()
            return
        }
        timer = Timer.scheduledTimer(withTimeInterval: 2, repeats: true) { [weak self] _ in
            Task { @MainActor in self?.refresh() }
        }
        refresh()
    }

    func invalidate() {
        epoch &+= 1
        directory.activate(nil)
        sessionLease = nil
        snapshot = nil
        stopRemote()
    }

    func reportDisconnect(_ error: Error) {
        let reason = error.localizedDescription
        message = SiteSnapshot.detail(reason) ?? "连接已断开，请检查网络和站点配置后重试"
    }

    func disconnect() {
        invalidate()
        disconnectAction?()
    }

    func refresh() {
        if let current = systemPhase?(), phase != current {
            if phase.acceptsStatus && current.acceptsStatus {
                // Fence late replies while an active viewer waits for the same lease.
                epoch &+= 1
                directory.activate(nil)
            } else { invalidate() }
            phase = current
            connectionSummary = current.message
            message = connectionSummary
        }
        guard phase.acceptsStatus, let request, refreshEpoch != epoch else { return }
        let version = epoch
        refreshEpoch = version
        DispatchQueue.global(qos:.utility).async { [weak self] in
            do {
                let raw = try request(["operation": "status"], { true })
                let snapshot = try JSONDecoder().decode(SiteSnapshot.self, from: raw)
                Task { @MainActor in
                    guard let self, self.finishRefresh(version) else { return }
                    self.apply(snapshot)
                }
            } catch { Task { @MainActor in
                guard let self, self.finishRefresh(version) else { return }
                self.directory.activate(nil)
                self.snapshot = nil
                self.connectionSummary = ""
                self.message = "暂时无法读取连接状态"
            } }
        }
    }

    private func apply(_ status: SiteSnapshot) {
        let sameSite = status.site_id == selected
        let active = sameSite && status.active && status.remote_active
        let lease = active ? status.lease?.id : nil
        if sessionLease != lease { stopRemote() }
        sessionLease = lease
        let next = sameSite ? status : nil
        if snapshot != next { snapshot = next }

        let online = sameSite && phase == .online
        if online, status.ready, let index = sites.firstIndex(where: { $0.id == selected && $0.trusted }) {
            sites[index].trusted = false
            persistSites()
        }
        if online, status.canBrowse, let account = status.lease {
            directory.activate(.init(site: selected, user: account.user_id, lease: account.id), request: request)
        } else { directory.activate(nil) }
        let summary = phase == .recovering ? phase.message : (sameSite ? status.label : "等待当前站点状态")
        if summary != connectionSummary { connectionSummary = summary; message = summary }
    }

    private func finishRefresh(_ version: UInt64) -> Bool {
        guard refreshEpoch == version else { return false }
        refreshEpoch = nil
        guard version == epoch else { return false }
        if let current = systemPhase?(), current != phase { refresh(); return false }
        return true
    }
}
