@MainActor protocol RemoteGestureOwner: AnyObject {
    func cancelGesture()
    func invalidatePointer()
    func pointerClick(_ button: Int) -> [[String: Any]]?
    func pointerWheel(_ delta: Int) -> [[String: Any]]?
}

/// The active surface owns gestures. Keyboard and toolbar events share its
/// session but can still be used while an overlay disables direct touch.
@MainActor final class RemoteInputFocus {
    private weak var owner: RemoteGestureOwner?
    private let submit: (Any) -> Bool
    var ready: (() -> Bool)?

    init(submit: @escaping (Any) -> Bool) { self.submit = submit }

    func owns(_ view: RemoteGestureOwner) -> Bool { owner === view }

    func attach(_ view: RemoteGestureOwner) {
        if owner != nil && !owns(view) { invalidatePointer(); release() }
        owner = view
    }

    func detach(_ view: RemoteGestureOwner) {
        guard owns(view) else { return }
        invalidatePointer()
        release()
        owner = nil
    }

    func cancelGesture() { owner?.cancelGesture() }
    func invalidatePointer() { owner?.invalidatePointer() }

    @discardableResult func release() -> Bool {
        cancelGesture()
        return submit(["type": "release"])
    }

    func click(_ button: Int) -> Bool {
        atPointer { $0.pointerClick(button) }
    }

    func wheel(_ delta: Int) -> Bool {
        atPointer { $0.pointerWheel(delta) }
    }

    private func atPointer(_ build: (RemoteGestureOwner) -> [[String: Any]]?) -> Bool {
        guard let surface = owner, ready?() == true else { return false }
        let batch = build(surface)
        guard release(), owns(surface), let batch else { return false }
        return send(batch)
    }

    func send(_ event: Any) -> Bool {
        owner != nil && ready?() == true && submit(event)
    }
}
