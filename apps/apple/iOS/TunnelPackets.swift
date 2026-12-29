import Foundation

// One outstanding NEPacketTunnelFlow read or one pending batch. Reconfigure
// never races a second read against the first. Stale batches stay with their
// original generation and are discarded on a network change.
final class TunnelPackets: @unchecked Sendable {
    typealias Read = (@escaping ([Data]) -> Void) -> Void
    private let read: Read
    private let deliver: (UInt64, Data) -> Int32
    private let queue = DispatchQueue(label: "org.netgo.tunnel.packets", qos: .userInitiated)
    private var generation: UInt64?
    private var pending = false
    private var closed = false

    init(read: @escaping Read, deliver: @escaping (UInt64, Data) -> Int32) {
        self.read = read
        self.deliver = deliver
    }

    func start(_ value: UInt64) {
        queue.async { [self] in
            guard !closed else { return }
            generation = value
            request()
        }
    }

    func stop() {
        queue.async { [self] in
            closed = true
            generation = nil
        }
    }

    private func request() {
        guard let generation, !pending else { return }
        pending = true
        read { [weak self] packets in
            self?.queue.async { [weak self] in
                self?.feed(packets, from: 0, generation: generation)
            }
        }
    }

    private func feed(_ packets: [Data], from index: Int, generation: UInt64) {
        if self.generation == generation {
            for i in index..<packets.count {
                let packet = packets[i]
                guard packet.count >= 20, packet.first.map({ $0 >> 4 }) == 4 else { continue }
                if deliver(generation, packet) == 1 {
                    queue.asyncAfter(deadline: .now() + .milliseconds(1)) { [weak self] in
                        self?.feed(packets, from: i, generation: generation)
                    }
                    return
                }
            }
        }
        pending = false
        request()
    }
}
