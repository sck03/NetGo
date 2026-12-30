@MainActor protocol RemoteGestureOwner: AnyObject {
    func cancelGesture()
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
        if owner != nil && !owns(view) { release() }
        owner = view
    }

    func detach(_ view: RemoteGestureOwner) {
        guard owns(view) else { return }
        release()
        owner = nil
    }

    func cancelGesture() { owner?.cancelGesture() }

    func release() {
        cancelGesture()
        _ = submit(["type": "release"])
    }

    func send(_ event: Any) -> Bool {
        owner != nil && ready?() == true && submit(event)
    }
}
