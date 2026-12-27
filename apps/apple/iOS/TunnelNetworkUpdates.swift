import Foundation

struct TunnelNetworkConfiguration: Equatable {
    let address: String
    let dns: [String]
    let routes: [String]

    init(address: String, dns: String, routes: String) {
        self.address = address
        let data = dns.data(using: .utf8) ?? Data()
        let value = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        self.dns = value?["Servers"] as? [String] ?? []
        self.routes = Array(Set(routes.split(separator: ";").map(String.init))).sorted()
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
        if let completion { if value == applied && !applying { completion(nil); return }; receipts.append((value, completion)) }
        desired = value
        drain()
    }

    func invalidate() {
        guard !closed else { return }
        revision &+= 1
        applied = nil
        drain()
    }

    func close() { closed = true; desired = nil; applied = nil; let pending = receipts; receipts = []; for (_, completion) in pending { completion(NSError(domain: "NetGo", code: 1)) } }

    private func drain() {
        guard !closed, !applying, let value = desired, value != applied else { return }
        applying = true
        let started = revision
        apply(value) { [weak self] error in
            guard let self = self, !self.closed else { return }
            self.applying = false
            if let error = error { self.close(); self.completed(error); return }
            if started == self.revision { self.applied = value }
            if self.desired == self.applied { let pending = self.receipts; self.receipts = []; for (requested, completion) in pending { completion(requested == self.applied ? nil : NSError(domain: "NetGo", code: 2)) }; self.completed(nil) }
            else { self.drain() }
        }
    }
}
