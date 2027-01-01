import UIKit

/// Finger taps are committed on lift or drag so a second finger can begin
/// scrolling without a spurious click. Physical mouse buttons stay immediate.
class RemoteTouchInput: UIView, RemoteGestureOwner {
    weak var viewer: RemoteViewer?
    private var acceptsInput: Bool { inputEnabled && viewer?.input.owns(self) == true }
    var platform = RemotePlatform.windows
    var takeRightClick: (() -> Bool)?
    private var primary: UITouch?
    private var start = CGPoint.zero
    private var last = CGPoint.zero
    private var button = 1
    private var pressed = false
    private var moved = false
    private var scrolling = false
    private var scrollRemainder = CGPoint.zero
    private var cursor = RemotePointer()
    private var trackpad = false
    private var pointerSensitivity: CGFloat = 1
    private var scrollSensitivity: CGFloat = 1
    private var inputEnabled = false
    private var zoom: CGFloat = 1
    private var pinchStart: CGFloat = 1
    var zoomChanged: ((CGFloat) -> Void)?
    private var offset = CGPoint.zero
    private var layoutSize = CGSize.zero
    private var pictureSize = CGSize.zero
    var viewport: RemoteViewport {
        RemoteViewport(viewport: bounds.size, picture: viewer?.pictureSize ?? .zero, zoom: zoom, offset: offset)
    }

    func configure(trackpad: Bool, zoom: CGFloat, input: Bool, pointer: Double, scroll: Double, picture: CGSize) {
        let pointer = CGFloat(pointer.isFinite ? min(2, max(0.5, pointer)) : 1)
        let scroll = CGFloat(scroll.isFinite ? min(2, max(0.5, scroll)) : 1)
        let changed = self.trackpad != trackpad || self.zoom != zoom || inputEnabled != input ||
            pointerSensitivity != pointer || scrollSensitivity != scroll
        guard changed || pictureSize != picture else { return }
        if self.trackpad != trackpad || self.zoom != zoom || RemoteViewport.remaps(pictureSize, picture) {
            invalidatePointer()
        }
        if changed { releaseInput() }
        self.trackpad = trackpad
        pointerSensitivity = pointer
        scrollSensitivity = scroll
        inputEnabled = input
        if !input && isFirstResponder { resignFirstResponder() }
        if pictureSize != picture { setNeedsLayout() }
        if self.zoom != zoom {
            self.zoom = zoom
            offset = .zero
            setNeedsLayout()
        }
    }

    override init(frame: CGRect) {
        super.init(frame: frame)
        clipsToBounds = true
        isMultipleTouchEnabled = true
        addGestureRecognizer(UIPinchGestureRecognizer(target: self, action: #selector(pinch(_:))))
        addGestureRecognizer(UIHoverGestureRecognizer(target: self, action: #selector(hover(_:))))
        let wheel = UIPanGestureRecognizer(target: self, action: #selector(scroll(_:)))
        wheel.allowedScrollTypesMask = .all
        wheel.allowedTouchTypes = []
        wheel.cancelsTouchesInView = false
        addGestureRecognizer(wheel)
        NotificationCenter.default.addObserver(self, selector: #selector(suspendInput),
                                               name: UIApplication.willResignActiveNotification, object: nil)
    }
    required init?(coder: NSCoder) { return nil }
    override var canBecomeFirstResponder: Bool { acceptsInput }

    override func layoutSubviews() {
        super.layoutSubviews()
        let picture = viewer?.pictureSize ?? .zero
        if bounds.size != layoutSize || picture != pictureSize {
            // Rotation, split view and a remote display switch invalidate any
            // held pointer coordinates without requiring a new media session.
            if bounds.size != layoutSize || RemoteViewport.remaps(pictureSize, picture) { suspendInput() }
            layoutSize = bounds.size
            pictureSize = picture
            offset = viewport.translation
        }
    }

    @objc private func pinch(_ gesture: UIPinchGestureRecognizer) {
        if gesture.state == .began { suspendInput(); pinchStart = zoom }
        guard gesture.state == .changed, gesture.scale.isFinite else { return }
        let next = min(4, max(1, pinchStart * gesture.scale))
        let ratio = next / zoom
        let focus = gesture.location(in: self)
        offset.x = focus.x - bounds.midX - (focus.x - bounds.midX - offset.x) * ratio
        offset.y = focus.y - bounds.midY - (focus.y - bounds.midY - offset.y) * ratio
        zoom = next
        offset = viewport.translation
        setNeedsLayout()
        zoomChanged?(zoom)
    }

    private func liveTouches(_ event: UIEvent?) -> [UITouch] {
        Array(event?.allTouches ?? []).filter { $0.view === self && $0.phase != .ended && $0.phase != .cancelled }
    }

    func invalidatePointer() { cursor = RemotePointer() }

    func pointerClick(_ button: Int) -> [[String: Any]]? {
        guard window?.windowScene?.activationState == .foregroundActive,
              layoutSize == bounds.size, let viewer, viewer.input.owns(self),
              !RemoteViewport.remaps(pictureSize, viewer.pictureSize) else { return nil }
        return cursor.click(button)
    }

    @objc private func suspendInput() {
        invalidatePointer()
        releaseInput()
    }

    private func releaseInput() {
        if acceptsInput { viewer?.input.release() } else { cancelGesture() }
    }

    func cancelGesture() {
        primary = nil
        cursor.release()
        scrolling = false
        pressed = false
        moved = false
        scrollRemainder = .zero
    }

    private func failed(_ message: String = "操作尚未发送，已松开按键，请重试") {
        releaseInput()
        viewer?.changed?(message)
    }

    private func send(_ point: CGPoint, _ action: RemotePointer.Action) {
        guard let viewer, acceptsInput else { return }
        if !cursor.send(point, button: button, action: action, submit: { viewer.input.send($0) }) { failed() }
    }

    private func absolute(_ point: CGPoint, _ action: RemotePointer.Action) {
        if let value = viewport.normalized(point, clamp: pressed) { send(value, action) }
        else if action == .up { releaseInput() }
    }

    private func press() {
        guard !pressed else { return }
        let point: CGPoint
        if trackpad, primary?.type != .indirectPointer { point = cursor.position }
        else {
            guard let location = viewport.normalized(start, clamp: false) else { return }
            point = location
        }
        pressed = true
        send(point, .down)
    }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
        if liveTouches(event).count > 1 {
            releaseInput()
            scrolling = true
            return
        }
        guard acceptsInput, !scrolling, primary == nil, let touch = touches.first else { return }
        becomeFirstResponder()
        primary = touch
        start = touch.location(in: self)
        last = start
        moved = false
        let mask = event?.buttonMask.rawValue ?? 0
        button = mask & 2 != 0 ? 2 : (mask & 4 != 0 ? 3 : 1)
        if touch.type == .indirectPointer { press() }
        else if !trackpad && takeRightClick?() == true { button = 2 }
        else {
            let delay = trackpad ? 450 : 130
            DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(delay)) { [weak self, weak touch] in
                guard let self, let touch, self.acceptsInput, self.primary === touch, !self.moved else { return }
                self.press()
            }
        }
    }

    override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?) {
        if scrolling {
            let active = liveTouches(event)
            guard active.count == 2 else { return }
            var delta = CGPoint.zero
            for touch in active where touches.contains(touch) {
                let point = touch.location(in: self), previous = touch.previousLocation(in: self)
                delta.x += (point.x - previous.x) / 2
                delta.y += (point.y - previous.y) / 2
            }
            if zoom > 1 {
                invalidatePointer()
                offset.x += delta.x
                offset.y += delta.y
                offset = viewport.translation
                setNeedsLayout()
            } else {
                let first = active[0].location(in: self), second = active[1].location(in: self)
                let center = CGPoint(x: (first.x + second.x) / 2, y: (first.y + second.y) / 2)
                let location: CGPoint? = trackpad ? cursor.position : viewport.normalized(center, clamp: false)
                if let location {
                    wheel(delta, at: location)
                }
            }
            return
        }
        guard let touch = primary, touches.contains(touch) else { return }
        let point = touch.location(in: self)
        if !moved && hypot(point.x - start.x, point.y - start.y) >= 5 { moved = true }
        if moved && button == 2 && touch.type != .indirectPointer { releaseInput(); return }
        if trackpad, touch.type != .indirectPointer {
            guard moved else { return }
            let delta = CGPoint(x: (point.x - last.x) * pointerSensitivity, y: (point.y - last.y) * pointerSensitivity)
            send(viewport.relative(from: cursor.position, delta: delta), .move)
            last = point
        } else {
            if moved { press() }
            if pressed { absolute(point, .move) }
        }
    }

    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
        if scrolling {
            if liveTouches(event).isEmpty { scrolling = false; scrollRemainder = .zero }
            return
        }
        guard let touch = primary, touches.contains(touch) else { return }
        let end = touch.location(in: self)
        moved = moved || hypot(end.x - start.x, end.y - start.y) >= 5
        if pressed {
            if trackpad && touch.type != .indirectPointer { send(cursor.position, .up) }
            else { absolute(touch.location(in: self), .up) }
        }
        else if trackpad && touch.type != .indirectPointer {
            if !moved { send(cursor.position, .click) }
        } else if !moved { absolute(start, .click) }
        primary = nil
        pressed = false
    }

    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) { releaseInput() }
    override func resignFirstResponder() -> Bool { releaseInput(); return super.resignFirstResponder() }
    override func didMoveToWindow() { super.didMoveToWindow(); if window == nil { suspendInput() } }

    @objc private func hover(_ gesture: UIHoverGestureRecognizer) {
        if primary == nil, gesture.state == .began || gesture.state == .changed {
            absolute(gesture.location(in: self), .move)
        }
    }

    @objc private func scroll(_ gesture: UIPanGestureRecognizer) {
        if gesture.state == .began || gesture.state == .changed {
            if let location = viewport.normalized(gesture.location(in: self), clamp: false) {
                wheel(gesture.translation(in: self), at: location)
            }
            gesture.setTranslation(.zero, in: self)
        }
        if gesture.state == .ended || gesture.state == .cancelled { scrollRemainder = .zero }
    }

    private func wheel(_ delta: CGPoint, at point: CGPoint) {
        guard acceptsInput, delta.x.isFinite, delta.y.isFinite else { return }
        var axes: [[String: Any]] = []
        func step(_ distance: CGFloat, horizontal: Bool) -> CGFloat {
            let amount = Int(max(-1200, min(1200, distance)))
            if amount != 0 { axes.append(["type": "wheel", "delta": amount, "horizontal": horizontal]) }
            return distance - CGFloat(amount)
        }
        scrollRemainder.x = step(max(-1200, min(1200, scrollRemainder.x + delta.x * 6 * scrollSensitivity)), horizontal: true)
        scrollRemainder.y = step(max(-1200, min(1200, scrollRemainder.y + delta.y * 6 * scrollSensitivity)), horizontal: false)
        guard !axes.isEmpty, let viewer else { return }
        if !cursor.send(point, button: button, action: .move, following: axes, submit: { viewer.input.send($0) }) { failed() }
    }

    override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) { keys(presses, down: true) }
    override func pressesEnded(_ presses: Set<UIPress>, with event: UIPressesEvent?) { keys(presses, down: false) }
    override func pressesCancelled(_ presses: Set<UIPress>, with event: UIPressesEvent?) { releaseInput() }
    private func keys(_ presses: Set<UIPress>, down: Bool) {
        guard acceptsInput else { return }
        var events: [[String: Any]] = []
        // UIPress arrives as a set. Send modifiers first on press and last on release.
        let keys = presses.compactMap(\.key).sorted {
            let a = $0.keyCode.rawValue, b = $1.keyCode.rawValue
            return down ? a > b : a < b
        }
        for key in keys {
            let hid = Int(key.keyCode.rawValue)
            if let code = RemoteKeys.hid(hid) {
                guard platform.supports(code) else { failed(remoteAccessMessage("remote_input_unsupported")); return }
                events.append(RemoteKeys.event(code, down: down, keypadEnter: hid == 88))
            } else if down && !key.characters.isEmpty {
                events.append(["type": "text", "text": key.characters])
            }
        }
        if !events.isEmpty && viewer?.input.send(events) != true { failed() }
    }
}
