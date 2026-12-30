@main
struct RemoteInputFocusTests {
    @MainActor final class Surface: RemoteGestureOwner {
        var holding = true
        func cancelGesture() { holding = false }
    }

    @MainActor static func main() {
        var events = [String]()
        let input = RemoteInputFocus { event in
            guard let fields = event as? [String: String], let kind = fields["type"] else { return false }
            events.append(kind)
            return true
        }
        let tap = ["type": "button"]
        let first = Surface(), second = Surface()
        input.attach(first)
        precondition(!input.send(tap))
        input.detach(first)
        precondition(events == ["release"])
        events.removeAll()
        input.ready = { true }
        precondition(!input.send(tap))
        first.holding = true
        input.attach(first)
        precondition(input.send(tap))
        input.attach(second)
        input.detach(first)
        precondition(!first.holding && second.holding && input.owns(second))
        precondition(events == ["button", "release"])
        input.ready = { false }
        input.release()
        precondition(!second.holding && !input.send(tap))
        input.ready = { true }
        precondition(input.send(tap))
        input.detach(second)
        precondition(!input.send(tap))
        precondition(events == ["button", "release", "release", "button", "release"])

        var transient: Surface? = Surface()
        input.attach(transient!)
        transient = nil
        precondition(!input.send(tap))
    }
}
