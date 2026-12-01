import Foundation

@main struct TunnelNetworkUpdatesTests {
    static func main() {
        let a = TunnelNetworkConfiguration(address: "100.96.0.2/32", dns: "{\"Servers\":[\"1.1.1.1\"]}", routes: "10.0.0.0/8;192.168.0.0/16")
        let same = TunnelNetworkConfiguration(address: a.address, dns: "{ \"Servers\": [\"1.1.1.1\"] }", routes: "192.168.0.0/16;10.0.0.0/8;10.0.0.0/8")
        let b = TunnelNetworkConfiguration(address: a.address, dns: "{\"Servers\":[\"9.9.9.9\"]}", routes: "10.0.0.0/8")
        var applied = [TunnelNetworkConfiguration]()
        var callbacks = [(Error?) -> Void]()
        var completed = 0
        let updates = TunnelNetworkUpdates(apply: { value, done in
            applied.append(value); callbacks.append(done)
        }, completed: { error in precondition(error == nil); completed += 1 })
        updates.request(a); updates.request(same); updates.request(b)
        precondition(applied == [a])
        callbacks.removeFirst()(nil)
        precondition(applied == [a, b] && completed == 0)
        callbacks.removeFirst()(nil)
        updates.request(b)
        precondition(applied.count == 2 && completed == 1)
        updates.invalidate()
        precondition(applied.count == 3)
        updates.invalidate()
        callbacks.removeFirst()(nil)
        precondition(applied.count == 4)
        callbacks.removeFirst()(nil)
        precondition(completed == 2)
        updates.request(a); updates.close(); callbacks.removeFirst()(nil)
        updates.request(b)
        precondition(applied.count == 5 && completed == 2)
        var failures = 0
        let failed = TunnelNetworkUpdates(apply: { _, done in done(NSError(domain: "test", code: 1)) }, completed: { error in
            precondition(error != nil); failures += 1
        })
        failed.request(a); failed.request(b)
        precondition(failures == 1)
        print("PASS network configuration deduplication, coalescing, recovery and cancellation")
    }
}
