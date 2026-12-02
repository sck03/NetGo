import Foundation
import NetworkExtension

// Synchronous provider IPC runs on worker queues. Only the session reference is shared.
final class TunnelControl {
    private let lock = NSLock()
    private var session: NETunnelProviderSession?

    func install(_ value: NETunnelProviderSession?) {
        lock.lock(); defer { lock.unlock() }
        session = value
    }
    private func snapshot() -> NETunnelProviderSession? {
        lock.lock(); defer { lock.unlock() }
        return session
    }
    private static func controlError(_ code: String) -> NSError {
        NSError(domain: "NetGo", code: 1, userInfo: [NSLocalizedDescriptionKey: code])
    }
    func send(_ method: String, _ path: String, _ body: String,
                      active: RemoteActivity, timeout: TimeInterval) throws -> String {
        guard active() else { throw Self.controlError("control_cancelled") }
        guard let session = snapshot(),
              session.status == .connected || session.status == .reasserting else {
            throw Self.controlError("remote_site_disconnected")
        }
        let id = UUID().uuidString
        let request = try JSONSerialization.data(withJSONObject: ["id": id, "method": method, "path": path, "body": body])
        let signal = DispatchSemaphore(value: 0), response = TunnelResponse()
        try session.sendProviderMessage(request) { data in response.store(data); signal.signal() }
        var completed = false
        defer {
            if !completed, let cancel = try? JSONSerialization.data(withJSONObject: ["cancel": id]) {
                try? session.sendProviderMessage(cancel) { _ in }
            }
        }
        let deadline = DispatchTime.now() + timeout
        while signal.wait(timeout: .now() + .milliseconds(50)) != .success {
            guard active(), snapshot() === session else { throw Self.controlError("control_cancelled") }
            guard DispatchTime.now() < deadline else { throw Self.controlError("control_timeout") }
        }
        completed = true
        guard active(), snapshot() === session else { throw Self.controlError("control_cancelled") }
        guard let data = response.load() else { throw Self.controlError("ipc_failed") }
        guard data.count <= 4 << 20 else { throw Self.controlError("control_response_too_large") }
        if let error = try ControlResponse.operationError(data) {
            throw Self.controlError(error)
        }
        return String(decoding: data, as: UTF8.self)
    }
}

private final class TunnelResponse {
    private let lock = NSLock()
    private var data: Data?
    func store(_ value: Data?) { lock.lock(); data = value; lock.unlock() }
    func load() -> Data? { lock.lock(); defer { lock.unlock() }; return data }
}
