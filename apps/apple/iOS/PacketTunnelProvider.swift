import NetworkExtension
import Network
import Foundation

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
    // Startup and shutdown may wait for Rust. Never block the queue that
    // must acknowledge a NetworkExtension configuration request.
    private let worker = DispatchQueue(label: "org.netgo.tunnel.worker")
    private var stopping = false
    private var stopped = false
    private var completions: [() -> Void] = []
    private let requests = TunnelRequestQueue()
    private let monitor = NWPathMonitor()
    private lazy var packets = TunnelPackets(read: { [weak self] finish in
        self?.packetFlow.readPackets { packets, _ in finish(packets) }
    }, deliver: { [weak self] generation, data in
        self?.bridge.deliver(generation: generation, packet: data) ?? -1
    })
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
            guard let options else {
                lifecycle?.fail(TunnelLifecycle.error("缺少站点或登录信息"))
                return
            }
            startConnection(options)
        }
    }

    private func startConnection(_ options: [String: NSObject]) {
        let root = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("NetGo", isDirectory: true)
        do {
            try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
            var location = root
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            try location.setResourceValues(values)
        } catch { lifecycle?.fail(error); return }
        let flow = packets
        bridge.beginReading = { [weak flow] generation in flow?.start(generation) }
        bridge.writePacket = { [weak self] data in
            self?.packetFlow.writePackets([data], withProtocols: [NSNumber(value: AF_INET)]) == true
        }
        bridge.applyNetwork = { [weak self] settings in
            guard let self else { return false }
            let receipt = NetworkApplyReceipt()
            self.queue.async { [weak self] in
                guard let self = self, !self.requests.isClosed else { receipt.finish(TunnelLifecycle.error("VPN 已停止")); return }
                self.networkUpdates.request(settings, completion: receipt.finish)
            }
            return receipt.wait()
        }
        worker.async { [self] in
            do {
                try bridge.start(root: root.path, options: options)
                queue.async { [self] in
                    guard !requests.isClosed else { return }
                    observeConnection()
                }
            } catch {
                queue.async { [self] in lifecycle?.fail(error) }
            }
        }
    }

    private static let statusRequest = Data(#"{"operation":"status"}"#.utf8)
    private struct Status: Decodable {
        let state: String
        let error: String
    }

    private func observeConnection() {
        monitor.pathUpdateHandler = { [weak self] path in
            guard let self = self, !self.requests.isClosed else { return }
            let available = path.status == .satisfied
            if available { self.networkUpdates.invalidate() }
            self.worker.async { [weak self] in
                _ = try? self?.bridge.execute(["operation": "network_changed", "available": available])
            }
        }
        monitor.start(queue: queue)
        let timer = DispatchSource.makeTimerSource(queue: queue)
        timer.schedule(deadline: .now(), repeating: .milliseconds(500), leeway: .milliseconds(100))
        timer.setEventHandler { [weak self] in
            guard let self = self, !self.requests.isClosed else { return }
            guard let data = self.bridge.message(Self.statusRequest),
                  let status = try? JSONDecoder().decode(Status.self, from: data) else {
                self.lifecycle?.fail(TunnelLifecycle.error("无法读取 VPN 状态")); return
            }
            let starting = self.lifecycle?.starting == true
            self.lifecycle?.update(state: status.state, message: status.error)
            if starting, self.lifecycle?.starting == false {
                self.statusTimer?.schedule(deadline: .now() + 2, repeating: .seconds(2), leeway: .milliseconds(250))
            }
        }
        statusTimer = timer
        timer.resume()
    }
    private func apply(_ value: TunnelNetworkConfiguration, completion: @escaping (Error?) -> Void) {
        guard value.prefix > 0, let mask = TunnelNetworkConfiguration.mask(value.prefix),
              IPv4Address(value.address) != nil else {
            completion(TunnelLifecycle.error("无效 VPN 地址"))
            return
        }
        let settings = NEPacketTunnelNetworkSettings(tunnelRemoteAddress: "127.0.0.1")
        let ipv4 = NEIPv4Settings(addresses: [value.address], subnetMasks: [mask])
        var routes = [NEIPv4Route]()
        for cidr in value.routes {
            let fields = cidr.split(separator: "/", omittingEmptySubsequences: false)
            guard fields.count == 2, IPv4Address(String(fields[0])) != nil,
                  let prefix = Int(fields[1]), let subnetMask = TunnelNetworkConfiguration.mask(prefix) else {
                completion(TunnelLifecycle.error("无效 VPN 路由"))
                return
            }
            routes.append(NEIPv4Route(destinationAddress: String(fields[0]), subnetMask: subnetMask))
        }
        ipv4.includedRoutes = routes
        settings.ipv4Settings = ipv4
        settings.mtu = 1280
        if !value.dns.isEmpty {
            settings.dnsSettings = NEDNSSettings(servers: value.dns)
            settings.dnsSettings?.matchDomains = [""]
        }
        setTunnelNetworkSettings(settings) { [weak self] error in
            self?.queue.async { [weak self] in
                guard let self = self, !self.requests.isClosed else { return }
                completion(error)
            }
        }
    }
    override func handleAppMessage(_ messageData: Data, completionHandler: ((Data?) -> Void)?) {
        guard messageData.count <= 2 * ClientContract.maxRequestBytes + 4096,
              let message = try? JSONSerialization.jsonObject(with: messageData) as? [String: Any] else {
            completionHandler?(Data("{\"error\":\"invalid_request\"}".utf8)); return
        }
        if let id = message["cancel"] as? String, UUID(uuidString: id) != nil {
            requests.cancel(id); completionHandler?(Data("{}".utf8)); return
        }
        guard let id = message["id"] as? String, UUID(uuidString: id) != nil,
              let operation = message["operation"] as? String,
              ["status", "remote_context", "remote_inventory", "remote_command", "sign_possession"].contains(operation) else {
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
        packets.stop()
        bridge.cancel()
        worker.async { [self] in destroyClient() }
    }

    private func destroyClient() {
        guard bridge.stop() else {
            worker.asyncAfter(deadline: .now() + 1) { [self] in destroyClient() }
            return
        }
        queue.async { [self] in
            stopped = true
            let callbacks = completions
            completions.removeAll()
            callbacks.forEach { $0() }
        }
    }
}
