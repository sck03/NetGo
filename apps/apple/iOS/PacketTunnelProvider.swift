import NetworkExtension
import Network
import NetGoApple

private final class NetworkApplyReceipt: @unchecked Sendable {
    private let signal = DispatchSemaphore(value: 0)
    private let lock = NSLock()
    private var succeeded = false
    func finish(_ error: Error?) { lock.lock(); succeeded = error == nil; lock.unlock(); signal.signal() }
    func wait() -> Bool { guard signal.wait(timeout: .now() + 5) == .success else { return false }; lock.lock(); defer { lock.unlock() }; return succeeded }
}

final class PacketTunnelProvider: NEPacketTunnelProvider {
    private let bridge = TunnelBridge()
    private let queue = DispatchQueue(label:"org.netgo.tunnel")
    private let cleanupQueue = DispatchQueue(label: "org.netgo.tunnel.cleanup")
    private var stopping = false
    private var stopped = false
    private var completions: [() -> Void] = []
    private let requests = TunnelRequestQueue()
    private let monitor = NWPathMonitor()
    private var descriptor: Int32 = -1
    private var lifecycle: TunnelLifecycle?
    private var statusTimer: DispatchSourceTimer?
    private lazy var networkUpdates = TunnelNetworkUpdates(apply: { [weak self] value, done in
        self?.apply(value, completion: done)
    }, completed: { [weak self] error in
        guard let self = self, !self.requests.isClosed else { return }
        if let error = error { self.lifecycle?.fail(error) }
        else { self.lifecycle?.networkApplied() }
    })

    override func startTunnel(options: [String: NSObject]?, completionHandler: @escaping (Error?) -> Void) {
        queue.async { [self] in
            guard !requests.isClosed, lifecycle == nil else { completionHandler(TunnelLifecycle.error("VPN 无法重复启动")); return }
            lifecycle = TunnelLifecycle(completion: completionHandler) { [weak self] error in
                guard let self = self else { return }
                self.beginShutdown()
                self.cancelTunnelWithError(error)
            }
            guard let options = options, let profile = options["profile"] as? String,
                  let alias = options["alias"] as? String, let password = options["password"] as? String else {
                lifecycle?.fail(TunnelLifecycle.error("缺少站点或登录信息")); return
            }
            let initial = NEPacketTunnelNetworkSettings(tunnelRemoteAddress: "127.0.0.1")
            initial.ipv4Settings = NEIPv4Settings(addresses: ["192.0.2.1"], subnetMasks: ["255.255.255.255"])
            initial.ipv4Settings?.includedRoutes = []
            initial.mtu = 1280
            setTunnelNetworkSettings(initial) { [weak self] error in
                guard let self = self else { return }
                self.queue.async {
                    if let error = error { self.lifecycle?.fail(error); return }
                    guard !self.requests.isClosed else { self.lifecycle?.stop(); return }
                    self.startConnection(options, profile: profile, alias: alias, password: password)
                }
            }
        }
    }

    private func startConnection(_ options: [String: NSObject], profile: String, alias: String, password: String) {
        var name = [CChar](repeating: 0, count: 32)
        descriptor = ng_apple_tunnel_descriptor(&name, name.count)
        guard descriptor >= 0 else { lifecycle?.fail(TunnelLifecycle.error("无法创建 VPN 接口")); return }
        let root = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("NetGo", isDirectory: true)
        do {
            try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
            var location = root
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            try location.setResourceValues(values)
        } catch { lifecycle?.fail(error); return }
        bridge.applyNetwork = { [weak self] ip, dns, routes in
            guard let self else { return false }
            let receipt = NetworkApplyReceipt()
            self.queue.async { [weak self] in
                guard let self = self, !self.requests.isClosed else { receipt.finish(TunnelLifecycle.error("VPN 已停止")); return }
                self.networkUpdates.request(TunnelNetworkConfiguration(address: ip, dns: dns, routes: routes), completion: receipt.finish)
            }
            return receipt.wait()
        }
        monitor.pathUpdateHandler = { [weak self] path in
            guard let self = self, !self.requests.isClosed else { return }
            if path.status == .satisfied { self.networkUpdates.invalidate() }
            self.bridge.networkAvailable(path.status == .satisfied)
        }
        monitor.start(queue: queue)
        let result = bridge.startRoot(root.path, profile: profile, alias: alias, password: password,
            importID: (options["import_id"] as? String) ?? "",
            trusted: (options["trusted"] as? NSNumber)?.boolValue ?? false,
            replace: (options["replace"] as? NSNumber)?.boolValue ?? false,
            internet: (options["internet"] as? NSNumber)?.boolValue ?? false,
            remember: (options["remember"] as? NSNumber)?.boolValue ?? false,
            restore: (options["restore"] as? NSNumber)?.boolValue ?? false,
            tunnelFD: descriptor)
        guard result.isEmpty, !requests.isClosed else {
            lifecycle?.fail(TunnelLifecycle.error(result.isEmpty ? "VPN 已停止" : result)); return
        }
        let timer = DispatchSource.makeTimerSource(queue: queue)
        timer.schedule(deadline: .now(), repeating: .milliseconds(500), leeway: .milliseconds(100))
        timer.setEventHandler { [weak self] in
            guard let self = self, !self.requests.isClosed else { return }
            let data = Data(self.bridge.status().utf8)
            guard let status = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let state = status["state"] as? String else {
                self.lifecycle?.fail(TunnelLifecycle.error("无法读取 VPN 状态")); return
            }
            let starting = self.lifecycle?.starting == true
            self.lifecycle?.update(state: state, message: status["error"] as? String ?? "")
            if starting, self.lifecycle?.starting == false {
                self.statusTimer?.schedule(deadline: .now() + 2, repeating: .seconds(2), leeway: .milliseconds(250))
            }
        }
        statusTimer = timer
        timer.resume()
    }
    private func apply(_ value: TunnelNetworkConfiguration, completion: @escaping (Error?) -> Void) {
        let parts = value.address.split(separator:"/"); guard parts.count == 2, let bits = Int(parts[1]), bits > 0, bits <= 32 else { completion(TunnelLifecycle.error("无效 VPN 地址")); return }
        let mask = UInt32.max << (32-bits), maskText = [24,16,8,0].map { String((mask >> $0) & 255) }.joined(separator:".")
        let settings = NEPacketTunnelNetworkSettings(tunnelRemoteAddress:"127.0.0.1")
        settings.ipv4Settings = NEIPv4Settings(addresses:[String(parts[0])],subnetMasks:[maskText]); settings.mtu = 1280
        var values = [NEIPv4Route(destinationAddress:String(parts[0]),subnetMask:maskText)]
        for value in value.routes {
            let fields = value.split(separator:"/"); guard fields.count == 2, let prefix = Int(fields[1]), prefix >= 0, prefix <= 32 else { continue }
            let mask = prefix == 0 ? UInt32(0) : UInt32.max << (32-prefix), text = [24,16,8,0].map { String((mask >> $0) & 255) }.joined(separator:".")
            values.append(NEIPv4Route(destinationAddress:String(fields[0]),subnetMask:text))
        }
        settings.ipv4Settings?.includedRoutes = values
        if !value.dns.isEmpty { settings.dnsSettings = NEDNSSettings(servers: value.dns); settings.dnsSettings?.matchDomains = [""] }
        setTunnelNetworkSettings(settings) { [weak self] error in
            self?.queue.async { [weak self] in
                guard let self = self, !self.requests.isClosed else { return }
                completion(error)
            }
        }
    }
    private func closeDescriptor() {
        if descriptor >= 0 { close(descriptor); descriptor = -1 }
    }
    override func handleAppMessage(_ messageData: Data, completionHandler: ((Data?) -> Void)?) {
        guard messageData.count <= 1 << 20,
              let message = try? JSONSerialization.jsonObject(with: messageData) as? [String: Any] else {
            completionHandler?(Data("{\"error\":\"invalid_request\"}".utf8)); return
        }
        if let id = message["cancel"] as? String, UUID(uuidString: id) != nil {
            requests.cancel(id); completionHandler?(Data("{}".utf8)); return
        }
        guard let id = message["id"] as? String, UUID(uuidString: id) != nil else {
            completionHandler?(Data("{\"error\":\"invalid_request\"}".utf8)); return
        }
        requests.submit(id: id, { [weak self] active in self?.bridge.message(messageData, active: active) }, completion: completionHandler)
    }
    override func stopTunnel(with reason: NEProviderStopReason, completionHandler: @escaping () -> Void) {
        requests.close()
        queue.async { [self] in
            if stopped { completionHandler(); return }
            completions.append(completionHandler)
            beginShutdown()
        }
    }

    // Only the provider queue changes lifecycle state. Resolve all outstanding
    // OS callbacks before waiting for the worker that requested them.
    private func beginShutdown() {
        guard !stopping else { return }
        stopping = true
        requests.close()
        statusTimer?.cancel()
        statusTimer = nil
        monitor.cancel()
        networkUpdates.close()
        lifecycle?.stop()
        lifecycle = nil
        bridge.cancel()
        cleanupQueue.async { [self] in destroyClient() }
    }

    private func destroyClient() {
        guard bridge.stop() else {
            cleanupQueue.asyncAfter(deadline: .now() + 1) { [self] in destroyClient() }
            return
        }
        queue.async { [self] in
            closeDescriptor()
            stopped = true
            let callbacks = completions
            completions.removeAll()
            callbacks.forEach { $0() }
        }
    }
}
