import Foundation
import CoreGraphics

@main
struct RemoteViewportTests {
    static func main() {
        let hd = CGSize(width: 1920, height: 1080)
        precondition(!RemoteViewport.remaps(hd, CGSize(width: 1280, height: 720)))
        precondition(!RemoteViewport.remaps(hd, CGSize(width: 854, height: 480)))
        precondition(RemoteViewport.remaps(hd, CGSize(width: 1080, height: 1920)))
        precondition(RemoteViewport.remaps(hd, .zero))
        var frame = RemoteViewport(viewport: CGSize(width: 400, height: 400),
                                   picture: CGSize(width: 1600, height: 900), zoom: 1, offset: .zero, pixelScale: 2)
        let middle = CGPoint(x: 0.5, y: 0.5)
        precondition(frame.normalized(CGPoint(x: 199.75, y: 199.75), clamp: false) == middle)
        precondition(frame.normalized(CGPoint(x: 200, y: 80), clamp: false) == nil)
        precondition(frame.normalized(CGPoint(x: -10, y: 400), clamp: true) == CGPoint(x: 0, y: 1))
        frame.zoom = 2
        frame.offset = CGPoint(x: 600, y: -180)
        precondition(frame.translation == CGPoint(x: 200, y: -25))
        precondition(frame.layerFrame.origin == CGPoint(x: 0, y: -225))
        precondition(frame.normalized(.zero, clamp: false) == CGPoint(x: 0, y: 50.0 / 449.5))
        precondition(frame.relative(from: middle, delta: CGPoint(x: -800, y: 999)) == CGPoint(x: 0, y: 1))
        frame.picture = .zero
        precondition(frame.normalized(.zero, clamp: true) == nil)

        for scale in [CGFloat(1), 2, 3] {
            let screen = CGSize(width: hd.width / scale, height: hd.height / scale)
            let viewport = RemoteViewport(viewport: screen, picture: hd, zoom: 1, offset: .zero, pixelScale: scale)
            for pixel in 0..<1920 {
                let location = CGPoint(x: CGFloat(pixel) / scale, y: screen.height / 2)
                let normalized = viewport.normalized(location, clamp: false)!
                let wire = Int((normalized.x * 65535).rounded())
                precondition((wire * 1919 + 32767) / 65535 == pixel)
            }
        }

        var gesture = TwoFingerGesture(.zero, CGPoint(x: 100, y: 0))
        precondition(gesture.update(CGPoint(x: 3, y: 0), CGPoint(x: 103, y: 0), zoom: 1) == .pending)
        precondition(gesture.center.x == 50)
        precondition(gesture.update(CGPoint(x: 6, y: 0), CGPoint(x: 106, y: 0), zoom: 1) == .scroll)
        precondition(gesture.update(.zero, CGPoint(x: 145, y: 0), zoom: 1) == .scroll)
        gesture = TwoFingerGesture(.zero, CGPoint(x: 100, y: 0))
        precondition(gesture.update(.zero, CGPoint(x: 120, y: 0), zoom: 1) == .viewport)
        precondition(gesture.update(.zero, CGPoint(x: 100, y: 0), zoom: 1) == .viewport)

        var cursor = RemotePointer()
        precondition(cursor.wheel(120) == nil)
        precondition(cursor.click(2) == nil)
        var batches = [[[String: Any]]]()
        func send(_ events: [[String: Any]]) -> Bool { batches.append(events); return true }
        precondition(cursor.send(middle, button: 1, action: .move, submit: send))
        precondition(cursor.send(middle, button: 1, action: .move, submit: send))
        precondition(batches.count == 1 && batches[0][0]["x"] as? Int == 32768)
        cursor.release()
        let wheel = cursor.wheel(-120)!
        precondition(wheel.count == 2 && wheel[0]["x"] as? Int == 32768 && wheel[1]["delta"] as? Int == -120)
        let click = cursor.click(2)!
        precondition(click.count == 3 && click[0]["x"] as? Int == 32768 && click[1]["button"] as? Int == 2)
        precondition(cursor.send(middle, button: 2, action: .click, submit: send))
        precondition(batches.count == 2 && batches[1].count == 3)
        precondition(batches[1][1]["down"] as? Bool == true && batches[1][2]["down"] as? Bool == false)
        precondition(!cursor.send(.zero, button: 1, action: .down, submit: { _ in false }))
        precondition(cursor.click(2) == nil)
        precondition(cursor.position == middle)
        cursor.release()
        precondition(cursor.send(middle, button: 1, action: .up, submit: send))
        precondition(batches[2][1]["down"] as? Bool == false)
    }
}
