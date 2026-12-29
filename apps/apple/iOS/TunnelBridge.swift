import Foundation
import NetGoApple

private final class Reply {
    let active: (() -> Bool)?
    var data: Data?
    init(_ active: (() -> Bool)?) { self.active = active }
}

private func stillActive(_ pointer: UnsafeMutableRawPointer?) -> Int32 {
    guard let pointer else { return 0 }
    let reply = Unmanaged<Reply>.fromOpaque(pointer).takeUnretainedValue()
    return reply.active?() == true ? 1 : 0
}

// Kept alive by the provider through a successful stop. Cancellation can
// interrupt a request, while destroy waits for the last borrowed handle.
final class TunnelBridge: @unchecked Sendable {
    private let condition = NSCondition()
    private var handle: OpaquePointer?
    private var calls = 0
    private var cancelled = false
    private var generation: UInt64?
    var applyNetwork: ((TunnelNetworkConfiguration) -> Bool)?
    var beginReading: ((UInt64) -> Void)?
    var writePacket: ((Data) -> Bool)?

    private func borrow<T>(_ body: (OpaquePointer) -> T) -> T? {
        condition.lock()
        guard let handle, !cancelled else { condition.unlock(); return nil }
        calls += 1
        condition.unlock()
        defer {
            condition.lock()
            calls -= 1
            if calls == 0 { condition.signal() }
            condition.unlock()
        }
        return body(handle)
    }

    func cancel() {
        condition.lock()
        defer { condition.unlock() }
        guard !cancelled else { return }
        cancelled = true
        generation = nil
        if let handle { ng_client_cancel(handle) }
    }

    // Called only by the provider's serial worker, also used for startup.
    func stop() -> Bool {
        cancel()
        condition.lock()
        while calls > 0 { condition.wait() }
        let current = handle
        condition.unlock()
        guard let current else { return true }
        guard ng_client_destroy(current) == 0 else { return false }
        condition.lock()
        handle = nil
        condition.unlock()
        return true
    }

    private func configure(_ json: UnsafePointer<CChar>, generation: UInt64) -> Bool {
        let data = Data(bytes: json, count: strlen(json))
        guard let value = try? JSONDecoder().decode(TunnelNetworkConfiguration.self, from: data),
              applyNetwork?(value) == true else { return false }
        condition.lock()
        guard !cancelled else { condition.unlock(); return false }
        self.generation = generation
        condition.unlock()
        beginReading?(generation)
        return true
    }

    private func write(_ bytes: UnsafePointer<UInt8>, count: Int, generation: UInt64) -> Bool {
        condition.lock()
        let active = self.generation == generation
        condition.unlock()
        return active && writePacket?(Data(bytes: bytes, count: count)) == true
    }

    func deliver(generation: UInt64, packet: Data) -> Int32 {
        borrow { handle in
            packet.withUnsafeBytes {
                ng_client_deliver_packet(handle, generation, $0.bindMemory(to: UInt8.self).baseAddress, $0.count)
            }
        } ?? -1
    }

    private func create(_ root: String) throws {
        var options = ng_platform_options()
        options.struct_size = UInt32(MemoryLayout<ng_platform_options>.size)
        options.abi_version = NG_PLATFORM_ABI
        options.context = Unmanaged.passUnretained(self).toOpaque()
        options.read = { _, name, out, capacity, length in
            guard let name, let out, let length, let data = SiteVault.read(String(cString: name)),
                  data.count <= capacity else { return -1 }
            data.copyBytes(to: out, count: data.count)
            length.pointee = data.count
            return 0
        }
        options.write = { _, name, bytes, size in
            guard let name, let bytes else { return -1 }
            return SiteVault.write(Data(bytes: bytes, count: size), to: String(cString: name)) ? 0 : -1
        }
        options.configure = { context, settings, generation in
            guard let context, let settings else { return -1 }
            let bridge = Unmanaged<TunnelBridge>.fromOpaque(context).takeUnretainedValue()
            return bridge.configure(settings, generation: generation) ? 0 : -1
        }
        options.write_packet = { context, generation, bytes, count in
            guard let context, let bytes else { return -1 }
            let bridge = Unmanaged<TunnelBridge>.fromOpaque(context).takeUnretainedValue()
            return bridge.write(bytes, count: count, generation: generation) ? 0 : -1
        }
        var created: OpaquePointer?
        guard ng_client_create(root, &options, &created) == 0, let created else {
            throw TunnelLifecycle.error("客户端启动失败")
        }
        condition.lock()
        handle = created
        let stopped = cancelled
        condition.unlock()
        if stopped { throw TunnelLifecycle.error("VPN 已停止") }
    }

    func message(_ input: Data, active: (() -> Bool)? = nil) -> Data? {
        let reply = Reply(active)
        let result = borrow { handle in
            input.withUnsafeBytes { bytes in
                ng_client_request(handle, bytes.bindMemory(to: UInt8.self).baseAddress, bytes.count,
                                  active == nil ? nil : stillActive, Unmanaged.passUnretained(reply).toOpaque()) {
                    context, data, size in
                    guard let context, let data else { return }
                    Unmanaged<Reply>.fromOpaque(context).takeUnretainedValue().data = Data(bytes: data, count: size)
                }
            }
        }
        guard result != nil else { return Data(#"{"error":"remote_site_disconnected"}"#.utf8) }
        return reply.data
    }

    @discardableResult
    func execute(_ request: [String: Any]) throws -> Data {
        let input = try JSONSerialization.data(withJSONObject: request, options: .withoutEscapingSlashes)
        guard let data = message(input) else { throw TunnelLifecycle.error("客户端没有响应") }
        if let code = try ControlResponse.operationError(data) {
            throw TunnelLifecycle.error(remoteAccessMessage(code))
        }
        return data
    }

    func start(root: String, options: [String: NSObject]) throws {
        guard let profile = options["profile"] as? String, profile.utf8.count <= ClientContract.maxProfileBytes,
              let site = try JSONSerialization.jsonObject(with: Data(profile.utf8)) as? [String: Any],
              let id = site["ID"] as? String, !id.isEmpty,
              let importID = options["import_id"] as? String, !importID.isEmpty,
              let alias = options["alias"] as? String, let password = options["password"] as? String
        else { throw TunnelLifecycle.error("缺少站点或登录信息") }
        func flag(_ name: String) -> Bool { (options[name] as? NSNumber)?.boolValue ?? false }

        try create(root)
        let receipt = "netgo.rust.import." + id
        if UserDefaults.standard.string(forKey: receipt) != importID {
            try execute(["operation": "import", "profile": profile, "trusted": flag("trusted")])
            UserDefaults.standard.set(importID, forKey: receipt)
        }
        if flag("restore") {
            try execute(["operation": "restore", "site": id])
        } else {
            try execute(["operation": "connect", "site": id, "alias": alias, "password": password,
                         "replace": flag("replace"), "internet": flag("internet"), "remember": flag("remember")])
        }
    }
}
