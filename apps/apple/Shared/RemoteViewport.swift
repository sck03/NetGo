import Foundation
import CoreGraphics

/// Geometry shared by CALayer layout, touch and indirect input. Keep the
/// letterbox outside the hit area even when a zoomed image is panned.
struct RemoteViewport {
    var viewport: CGSize
    var picture: CGSize
    var zoom: CGFloat
    var offset: CGPoint
    let pixelScale: CGFloat

    // UIKit reports points, but 65535 represents the final visible pixel.
    private func span(_ extent: CGFloat) -> CGFloat {
        let pixel = 1 / max(1, pixelScale)
        return max(pixel, extent - pixel)
    }

    // A scaler may round each side to an even pixel. Preserve a held drag
    // when the picture maps to the same aspect within that rounding error.
    static func remaps(_ before: CGSize, _ after: CGSize) -> Bool {
        if before == after { return false }
        guard before.width > 0, before.height > 0, after.width > 0, after.height > 0 else { return true }
        let delta = abs(before.width * after.height - after.width * before.height)
        return delta > 2 * max(before.width, before.height, after.width, after.height)
    }

    private var imageSize: CGSize {
        guard viewport.width > 0, viewport.height > 0, picture.width > 0, picture.height > 0 else { return .zero }
        let factor = zoom * min(viewport.width / picture.width, viewport.height / picture.height)
        return CGSize(width: picture.width * factor, height: picture.height * factor)
    }

    var translation: CGPoint {
        let size = imageSize
        let dx = max(0, (size.width - viewport.width) / 2)
        let dy = max(0, (size.height - viewport.height) / 2)
        return CGPoint(x: max(-dx, min(dx, offset.x)), y: max(-dy, min(dy, offset.y)))
    }

    private func centered(_ size: CGSize) -> CGRect {
        let delta = translation
        return CGRect(x: (viewport.width - size.width) / 2 + delta.x,
                      y: (viewport.height - size.height) / 2 + delta.y,
                      width: size.width, height: size.height)
    }

    var layerFrame: CGRect {
        centered(CGSize(width: viewport.width * zoom, height: viewport.height * zoom))
    }

    func normalized(_ point: CGPoint, clamp: Bool) -> CGPoint? {
        let image = centered(imageSize)
        guard !image.isEmpty, point.x.isFinite, point.y.isFinite, clamp || image.contains(point) else { return nil }
        return CGPoint(x: min(1, max(0, (point.x - image.minX) / span(image.width))),
                       y: min(1, max(0, (point.y - image.minY) / span(image.height))))
    }

    func relative(from position: CGPoint, delta: CGPoint) -> CGPoint {
        let size = imageSize
        return CGPoint(x: min(1, max(0, position.x + delta.x / span(size.width))),
                       y: min(1, max(0, position.y + delta.y / span(size.height))))
    }
}

struct TwoFingerGesture {
    enum Mode { case pending, scroll, viewport }
    private(set) var mode: Mode = .pending
    let origin: CGPoint
    private(set) var center: CGPoint
    private(set) var span: CGFloat

    init(_ a: CGPoint, _ b: CGPoint) {
        origin = CGPoint(x: (a.x + b.x) / 2, y: (a.y + b.y) / 2)
        center = origin
        span = max(1, hypot(a.x - b.x, a.y - b.y))
    }

    // Preserve all motion while deciding. Once locked, a scroll never also zooms.
    mutating func update(_ a: CGPoint, _ b: CGPoint, zoom: CGFloat) -> Mode {
        let next = TwoFingerGesture(a, b)
        if mode == .pending {
            if abs(next.span / span - 1) > 0.05 { mode = .viewport }
            else if hypot(next.center.x - origin.x, next.center.y - origin.y) > 5 {
                mode = zoom > 1.01 ? .viewport : .scroll
            } else { return .pending }
        }
        span = next.span
        center = next.center
        return mode
    }
}

struct RemotePointer {
    enum Action { case move, down, up, click }
    private(set) var position = CGPoint(x: 0.5, y: 0.5)
    private var last: CGPoint?
    private var deduplicate = false

    mutating func release() { deduplicate = false }

    func click(_ button: Int) -> [[String: Any]]? {
        last.map { events(at: $0, button: button, action: .click) }
    }

    func wheel(_ delta: Int) -> [[String: Any]]? {
        last.map {
            events(at: $0, button: 1, action: .move) +
                [["type": "wheel", "delta": min(1200, max(-1200, delta)), "horizontal": false]]
        }
    }

    private func events(at location: CGPoint, button: Int, action: Action) -> [[String: Any]] {
        var batch: [[String: Any]] = [["type": "move", "x": Int(location.x), "y": Int(location.y)]]
        if action == .down || action == .click { batch.append(["type": "button", "button": button, "down": true]) }
        if action == .up || action == .click { batch.append(["type": "button", "button": button, "down": false]) }
        return batch
    }

    mutating func send(_ point: CGPoint, button: Int, action: Action, following: [[String: Any]] = [], submit: ([[String: Any]]) -> Bool) -> Bool {
        guard (0...1).contains(point.x), (0...1).contains(point.y) else { last = nil; return false }
        let location = CGPoint(x: (point.x * 65535).rounded(), y: (point.y * 65535).rounded())
        if deduplicate, action == .move, following.isEmpty, last == location { return true }
        var batch = events(at: location, button: button, action: action)
        batch.append(contentsOf: following)
        guard submit(batch) else { last = nil; return false }
        position = point
        last = location
        deduplicate = true
        return true
    }
}
