import Foundation

@main struct TunnelLifecycleTests {
    static func main() {
        var completed = 0, terminated = 0
        let ready = TunnelLifecycle(completion: { error in precondition(error == nil); completed += 1 }, terminate: { _ in terminated += 1 })
        ready.update(state: "probing", message: "")
        ready.update(state: "connected", message: "")
        precondition(completed == 0)
        ready.networkApplied()
        ready.networkApplied()
        precondition(completed == 1)
        ready.update(state: "negotiating", message: "")
        precondition(terminated == 0)
        ready.update(state: "failed", message: "lease_expired")
        ready.update(state: "failed", message: "lease_expired")
        precondition(completed == 1 && terminated == 1)
        let failed = TunnelLifecycle(completion: { error in precondition(error != nil); completed += 1 }, terminate: { _ in terminated += 1 })
        failed.update(state: "failed", message: "invalid_password")
        failed.stop()
        precondition(completed == 2 && terminated == 2)
        let now = Date()
        let timeout = TunnelLifecycle(now: now, completion: { error in precondition(error != nil); completed += 1 }, terminate: { _ in terminated += 1 })
        timeout.update(state: "probing", message: "", now: now.addingTimeInterval(61))
        let cancelled = TunnelLifecycle(completion: { error in precondition(error != nil); completed += 1 }, terminate: { _ in preconditionFailure("stop is not failure") })
        cancelled.stop(); cancelled.networkApplied(); cancelled.update(state: "connected", message: "")
        precondition(completed == 4 && terminated == 3)
        print("PASS tunnel readiness, terminal failure, timeout and cancellation")
    }
}
