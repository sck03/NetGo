import Foundation

// Confined to the provider queue. Startup is ready only after both the product
// session and its actual network settings are ready; completion fires once.
final class TunnelLifecycle {
    private var completion: ((Error?) -> Void)?
    private let terminate: (Error) -> Void
    private let deadline: Date
    private var networkReady = false
    private var connected = false
    private var ended = false
    var starting: Bool { completion != nil }

    init(now: Date = Date(), completion: @escaping (Error?) -> Void, terminate: @escaping (Error) -> Void) {
        self.completion = completion
        self.terminate = terminate
        deadline = now.addingTimeInterval(60)
    }
    func networkApplied() {
        guard !ended else { return }
        networkReady = true
        resolve()
    }
    func update(state: String, message: String, now: Date = Date()) {
        guard !ended else { return }
        connected = ClientContract.readyStates.contains(state)
        if state == "failed" || state == "disconnected" {
            fail(Self.error(message.isEmpty ? "VPN 连接已结束" : message))
        } else if completion != nil && now >= deadline {
            fail(Self.error("VPN 连接超时，请检查网络和登录信息"))
        } else {
            resolve()
        }
    }
    private func resolve() {
        guard connected, networkReady, let complete = completion else { return }
        completion = nil
        complete(nil)
    }
    func fail(_ error: Error) {
        guard !ended else { return }
        ended = true
        let complete = completion
        completion = nil
        // Termination also releases the provider's monitor and native resources.
        terminate(error)
        complete?(error)
    }
    func stop() {
        guard !ended else { return }
        ended = true
        let complete = completion
        completion = nil
        complete?(Self.error("VPN 已停止"))
    }
    static func error(_ message: String) -> Error {
        NSError(domain: "NetGo", code: 3, userInfo: [NSLocalizedDescriptionKey: message])
    }
}
