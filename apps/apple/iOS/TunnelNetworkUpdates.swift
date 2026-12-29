import Foundation

struct TunnelNetworkConfiguration: Equatable, Decodable {
    let address: String
    let prefix: Int
    let dns: [String]
    let routes: [String]

    static func mask(_ prefix: Int) -> String? {
        guard (0...32).contains(prefix) else { return nil }
        let bits = prefix == 0 ? 0 : UInt32.max << (32 - prefix)
        return [24, 16, 8, 0].map { String((bits >> $0) & 255) }.joined(separator: ".")
    }
}

// Confined to the provider queue. Keep at most one OS request and one desired
// snapshot; duplicates do not reconfigure the interface. Recovery invalidates
// the applied snapshot even when the addresses/routes have not changed.
final class TunnelNetworkUpdates {
    typealias Apply = (TunnelNetworkConfiguration, @escaping (Error?) -> Void) -> Void
    private let apply: Apply
    private let completed: (Error?) -> Void
    private var desired: TunnelNetworkConfiguration?
    private var applied: TunnelNetworkConfiguration?
    private var applying = false
    private var revision: UInt64 = 0
    private var closed = false
    private var receipts: [(TunnelNetworkConfiguration, (Error?) -> Void)] = []

    init(apply: @escaping Apply, completed: @escaping (Error?) -> Void) {
        self.apply = apply
        self.completed = completed
    }

    func request(_ value: TunnelNetworkConfiguration, completion: ((Error?) -> Void)? = nil) {
        guard !closed else { completion?(NSError(domain: "NetGo", code: 1)); return }
        if let completion {
            if value == applied && !applying { completion(nil); return }
            receipts.append((value, completion))
        }
        desired = value
        drain()
    }

    func invalidate() {
        guard !closed else { return }
        revision &+= 1
        applied = nil
        drain()
    }

    func close() {
        closed = true
        desired = nil
        applied = nil
        completePending(error: NSError(domain: "NetGo", code: 1))
    }

    private func completePending(error: Error? = nil) {
        let pending = receipts
        receipts.removeAll()
        for (requested, completion) in pending {
            completion(error ?? (requested == applied ? nil : NSError(domain: "NetGo", code: 2)))
        }
    }

    private func drain() {
        guard !closed, !applying, let value = desired, value != applied else { return }
        applying = true
        let started = revision
        apply(value) { [weak self] error in
            guard let self = self, !self.closed else { return }
            self.applying = false
            if let error = error { self.close(); self.completed(error); return }
            if started == self.revision { self.applied = value }
            if self.desired == self.applied {
                self.completePending()
                self.completed(nil)
            } else {
                self.drain()
            }
        }
    }
}
