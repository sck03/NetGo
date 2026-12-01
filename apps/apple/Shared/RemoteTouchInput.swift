#if os(iOS)
import UIKit

// Touch/keyboard state belongs to the input adapter, independently of rendering.
class RemoteTouchInput: UIView {
    weak var viewer: RemoteViewer?
    private var primary: UITouch?
    private var button = 1
    private var scrolling = false
    private var scrollRemainder = CGPoint.zero

    override init(frame: CGRect) {
        super.init(frame: frame)
        isMultipleTouchEnabled = true
        addGestureRecognizer(UIHoverGestureRecognizer(target:self, action:#selector(hover(_:))))
        let wheel = UIPanGestureRecognizer(target:self,action:#selector(scroll(_:)))
        wheel.allowedScrollTypesMask = .all
        wheel.allowedTouchTypes = []
        wheel.cancelsTouchesInView = false
        addGestureRecognizer(wheel)
    }
    required init?(coder: NSCoder) { super.init(coder:coder); isMultipleTouchEnabled = true }
    override var canBecomeFirstResponder: Bool { true }
    private func liveTouches(_ event: UIEvent?) -> [UITouch] {
        Array(event?.allTouches ?? []).filter { $0.view === self && $0.phase != .ended && $0.phase != .cancelled }
    }
    private func release() {
        viewer?.input(["type":"release"])
        primary = nil; scrolling = false; scrollRemainder = .zero
    }
    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
        becomeFirstResponder()
        if liveTouches(event).count > 1 {
            release(); scrolling = true
            return
        }
        guard !scrolling, primary == nil, let touch = touches.first else { return }
        primary = touch
        let mask = event?.buttonMask.rawValue ?? 0
        button = mask & 2 != 0 ? 2 : (mask & 4 != 0 ? 3 : 1)
        pointer(touch.location(in:self), down:true)
    }
    override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?) {
        if scrolling {
            let active = liveTouches(event)
            guard active.count == 2 else { return }
            for touch in active where touches.contains(touch) {
                let point = touch.location(in:self), previous = touch.previousLocation(in:self)
                scrollRemainder.x += (point.x - previous.x) * 3
                scrollRemainder.y += (point.y - previous.y) * 3
            }
            scrollRemainder.y = wheel(scrollRemainder.y, horizontal:false)
            scrollRemainder.x = wheel(scrollRemainder.x, horizontal:true)
        } else if let touch = primary, touches.contains(touch) {
            pointer(touch.location(in:self), down:nil)
        }
    }
    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
        if scrolling {
            if liveTouches(event).isEmpty { release() }
        } else if let touch = primary, touches.contains(touch) {
            pointer(touch.location(in:self), down:false); primary = nil
        }
    }
    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) { release() }
    override func resignFirstResponder() -> Bool { release(); return super.resignFirstResponder() }
    override func didMoveToWindow() { super.didMoveToWindow(); if window == nil { release() } }
    private func pointer(_ point: CGPoint, down: Bool?) {
        viewer?.pointer(x:point.x,y:point.y,viewWidth:bounds.width,viewHeight:bounds.height,down:down,button:button)
    }
    @objc private func hover(_ gesture: UIHoverGestureRecognizer) {
        if gesture.state == .began || gesture.state == .changed { pointer(gesture.location(in:self),down:nil) }
    }
    @objc private func scroll(_ gesture: UIPanGestureRecognizer) {
        if gesture.state == .began || gesture.state == .changed {
            pointer(gesture.location(in:self),down:nil)
            let delta = gesture.translation(in:self)
            gesture.setTranslation(.zero,in:self)
            scrollRemainder.x += delta.x * 6; scrollRemainder.y += delta.y * 6
            scrollRemainder.y = wheel(scrollRemainder.y,horizontal:false)
            scrollRemainder.x = wheel(scrollRemainder.x,horizontal:true)
        }
        if gesture.state == .ended || gesture.state == .cancelled { scrollRemainder = .zero }
    }
    private func wheel(_ remainder: CGFloat, horizontal: Bool) -> CGFloat {
        let delta = Int(max(-1200,min(1200,remainder)))
        if delta != 0 { viewer?.input(["type":"wheel","delta":delta,"horizontal":horizontal]) }
        return remainder - CGFloat(delta)
    }
    override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) { keys(presses,down:true) }
    override func pressesEnded(_ presses: Set<UIPress>, with event: UIPressesEvent?) { keys(presses,down:false) }
    override func pressesCancelled(_ presses: Set<UIPress>, with event: UIPressesEvent?) { release() }
    private func keys(_ presses: Set<UIPress>, down: Bool) {
        for press in presses {
            guard let key = press.key else { continue }
            let hid = Int(key.keyCode.rawValue)
            if let code = RemoteKeys.hid(hid) { viewer?.input(RemoteKeys.event(code,down:down,keypadEnter:hid == 88)) }
            else if down && !key.characters.isEmpty { viewer?.input(["type":"text","text":key.characters]) }
        }
    }
}
#endif
