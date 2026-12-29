import Foundation

@main struct TunnelNetworkUpdatesTests {
    static func main() throws {
        let a = TunnelNetworkConfiguration(address: "100.96.0.2", prefix: 32, dns: ["1.1.1.1"], routes: ["10.0.0.0/8","192.168.0.0/16"])
        let json = #"{"name":"NetGo","address":"100.96.0.2","prefix":32,"dns":["1.1.1.1"],"routes":["10.0.0.0/8","192.168.0.0/16"]}"#
        let same = try JSONDecoder().decode(TunnelNetworkConfiguration.self, from: Data(json.utf8))
        precondition(same == a && TunnelNetworkConfiguration.mask(32) == "255.255.255.255")
        precondition(TunnelNetworkConfiguration.mask(0) == "0.0.0.0" && TunnelNetworkConfiguration.mask(33) == nil)
        let b = TunnelNetworkConfiguration(address: a.address, prefix: 32, dns: ["9.9.9.9"], routes: ["10.0.0.0/8"])
        var applied = [TunnelNetworkConfiguration]()
        var callbacks = [(Error?) -> Void]()
        var completed = 0
        let updates = TunnelNetworkUpdates(apply: { value, done in
            applied.append(value); callbacks.append(done)
        }, completed: { error in precondition(error == nil); completed += 1 })
        var results = [Bool]()
        updates.request(a) { results.append($0 == nil) }
        updates.request(same)
        updates.request(b) { results.append($0 == nil) }
        precondition(applied == [a])
        callbacks.removeFirst()(nil)
        precondition(applied == [a, b] && completed == 0)
        callbacks.removeFirst()(nil)
        precondition(results == [false, true])
        updates.request(b) { results.append($0 == nil) }
        precondition(applied.count == 2 && completed == 1 && results == [false, true, true])
        updates.invalidate()
        precondition(applied.count == 3)
        updates.invalidate()
        callbacks.removeFirst()(nil)
        precondition(applied.count == 4)
        callbacks.removeFirst()(nil)
        precondition(completed == 2)
        updates.request(a) { results.append($0 == nil) }
        updates.close()
        callbacks.removeFirst()(nil)
        updates.request(b) { results.append($0 == nil) }
        precondition(applied.count == 5 && completed == 2 && results == [false, true, true, false, false])
        var failures = 0
        let failed = TunnelNetworkUpdates(apply: { _, done in done(NSError(domain: "test", code: 1)) }, completed: { error in
            precondition(error != nil); failures += 1
        })
        failed.request(a); failed.request(b)
        precondition(failures == 1)
        print("PASS network configuration deduplication, coalescing, recovery and cancellation")
    }
}
