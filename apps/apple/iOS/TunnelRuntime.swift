import NetworkExtension
import SwiftUI

// Preference changes and notifications are serialized with presentation on the main actor.
@MainActor final class TunnelRuntime: ObservableObject {
    private static let bundleID = "org.netgo.client.ios.tunnel"
    private let control = TunnelControl()
    private var manager: NETunnelProviderManager?
    private var generation: UInt64 = 0
    private var loading = false
    private var pending: SystemTunnelPhase?
    private var observation: NSObjectProtocol?

    deinit { if let observation { NotificationCenter.default.removeObserver(observation) } }

    private static func saved() async throws -> NETunnelProviderManager? {
        let managers = try await NETunnelProviderManager.loadAllFromPreferences()
        return managers.first { ($0.protocolConfiguration as? NETunnelProviderProtocol)?.providerBundleIdentifier == bundleID }
    }

    private var phase: SystemTunnelPhase {
        if let pending { return pending }
        switch manager?.connection.status ?? .invalid {
        case .connected: return .online
        case .connecting: return .starting
        case .reasserting: return .recovering
        case .disconnecting: return .stopping
        default: return .offline
        }
    }

    private func install(_ value: NETunnelProviderManager, model: ClientModel) {
        if let observation { NotificationCenter.default.removeObserver(observation) }
        manager = value
        control.install(value.connection as? NETunnelProviderSession)
        observation = NotificationCenter.default.addObserver(forName: .NEVPNStatusDidChange, object: value.connection, queue: .main) { [weak self, weak value, weak model] _ in
            Task { @MainActor in
                guard let self, let value, self.manager === value, let model else { return }
                let wasActive = model.connected
                model.refresh()
                guard wasActive, self.phase == .offline else { return }
                let version = self.generation
                value.connection.fetchLastDisconnectError { [weak self, weak model] error in
                    guard let error else { return }
                    Task { @MainActor in
                        guard let self, self.generation == version, self.phase == .offline else { return }
                        model?.reportDisconnect(error)
                    }
                }
            }
        }
    }

    func attach(_ model: ClientModel) {
        model.systemPhase = { [weak self] in self?.phase ?? .offline }
        model.connectAction = { [weak self, weak model] site, alias, password, internet, replace in
            guard let self, let model else { return }
            self.connect(site, alias: alias, password: password, internet: internet, replace: replace, model: model)
        }
        model.disconnectAction = { [weak self, weak model] in
            if let model { self?.disconnect(model) }
        }
        model.request = { [control] method, path, body in
            try control.send(method, path, body, active: { true }, timeout: 22)
        }
        model.remoteRequest = { [control] method, path, body, active in
            try control.send(method, path, body, active: active, timeout: 4)
        }
        guard manager == nil, !loading, pending == nil else { model.refresh(); return }
        loading = true
        let version = generation
        Task {
            defer { if generation == version { loading = false } }
            do {
                let saved = try await Self.saved()
                guard generation == version else { return }
                if let saved { install(saved, model: model) }
                model.refresh()
            } catch { report(error, version: version, model: model) }
        }
    }

    private func begin(_ phase: SystemTunnelPhase, model: ClientModel) -> UInt64 {
        generation &+= 1
        loading = false
        pending = phase
        model.refresh()
        return generation
    }

    private func report(_ error: Error, version: UInt64, model: ClientModel) {
        guard generation == version else { return }
        pending = nil
        model.refresh()
        model.reportDisconnect(error)
    }

    private func disconnect(_ model: ClientModel) {
        let version = begin(.stopping, model: model)
        Task {
            do {
                // A stop issued during initial preference loading must reach the saved tunnel.
                var target = manager
                if target == nil { target = try await Self.saved() }
                guard generation == version else { return }
                if let target {
                    if manager !== target { install(target, model: model) }
                    target.connection.stopVPNTunnel()
                }
                pending = nil
                model.refresh()
            } catch { report(error, version: version, model: model) }
        }
    }

    private func connect(_ site: SiteItem, alias: String, password: String, internet: Bool, replace: Bool, model: ClientModel) {
        let version = begin(.starting, model: model)
        Task {
            do {
                let target = try await Self.saved() ?? NETunnelProviderManager()
                guard generation == version else { return }
                let config = NETunnelProviderProtocol()
                config.providerBundleIdentifier = Self.bundleID
                config.serverAddress = site.name
                target.protocolConfiguration = config
                target.localizedDescription = "NetGo"
                target.isEnabled = true
                try await target.saveToPreferences()
                guard generation == version else { return }
                try await target.loadFromPreferences()
                guard generation == version else { return }
                install(target, model: model)
                try target.connection.startVPNTunnel(options: ["profile": site.raw as NSString, "alias": alias as NSString, "password": password as NSString, "internet": NSNumber(value: internet), "replace": NSNumber(value: replace), "import_id": site.importID as NSString, "trusted": NSNumber(value: site.trusted)])
                pending = nil
                model.refresh()
            } catch { report(error, version: version, model: model) }
        }
    }
}
