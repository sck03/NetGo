import Foundation

@main struct TunnelPacketsTests {
    static func main() {
        let issued = DispatchSemaphore(value: 0)
        let blocked = DispatchSemaphore(value: 0)
        let resume = DispatchSemaphore(value: 0)
        var pending: (([Data]) -> Void)?
        var attempts = [Int]()
        var received = [Data]()
        let flow = TunnelPackets(read: { callback in
            precondition(pending == nil, "more than one outstanding read")
            pending = callback
            issued.signal()
        }, deliver: { epoch, data in
            precondition(epoch == 2)
            let id = Int(data[1])
            attempts.append(id)
            if attempts.count == 1 { return 1 }
            if id == 99 {
                blocked.signal()
                precondition(resume.wait(timeout: .now() + 2) == .success)
                return 1
            }
            received.append(data)
            return 0
        })
        func take() -> ([Data]) -> Void {
            precondition(issued.wait(timeout: .now() + 2) == .success)
            defer { pending = nil }
            return pending!
        }
        func packet(_ id: Int) -> Data {
            var data = Data(repeating: 0, count: 1280 - id)
            data[0] = 0x45
            data[1] = UInt8(id)
            return data
        }

        flow.start(1)
        let first = take()
        flow.start(2)
        first([packet(90)]) // outstanding read from an earlier generation
        let batch = (0..<64).map(packet)
        take()([Data(), Data(repeating: 0x60, count: 80)] + batch)
        let second = take()
        precondition(attempts == [0] + Array(0..<64))
        precondition(received == batch && received.reduce(0) { $0 + $1.count } > 65536)
        second([packet(99), packet(100)])
        precondition(blocked.wait(timeout: .now() + 2) == .success)
        flow.start(3)
        resume.signal()
        let last = take()
        precondition(attempts.last == 99 && attempts.count == 66)
        flow.stop()
        last([packet(101)])
        precondition(issued.wait(timeout: .now() + .milliseconds(80)) == .timedOut)
        print("PASS single packet read, packet boundaries, retries, generation changes and stop")
    }
}
