@main
struct RemoteInputFocusTests {
    @MainActor final class Surface: RemoteGestureOwner {
        var holding = true
        var located = true
        func cancelGesture() { holding = false }
        func invalidatePointer() { located = false }
        func pointerClick(_ button: Int) -> [[String: Any]]? {
            located ? [["type": "move"], ["type": "button", "button": button]] : nil
        }
    }

    @MainActor static func main() {
        var events = [String]()
        let input = RemoteInputFocus { event in
            if let batch = event as? [[String: Any]] {
                events.append(contentsOf: batch.compactMap { $0["type"] as? String })
                return true
            }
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
        events.removeAll()
        precondition(input.click(2))
        precondition(events == ["release", "move", "button"])
        input.invalidatePointer()
        precondition(!input.click(2))
        precondition(events.last == "release")
        transient = nil
        precondition(!input.send(tap))
    }
}
