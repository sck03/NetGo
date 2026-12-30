import Foundation
import CoreGraphics

/// Geometry shared by CALayer layout, touch and indirect input. Keep the
/// letterbox outside the hit area even when a zoomed image is panned.
struct RemoteViewport {
    var viewport: CGSize
    var picture: CGSize
    var zoom: CGFloat
    var offset: CGPoint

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
        return CGPoint(x: min(1, max(0, (point.x - image.minX) / image.width)),
                       y: min(1, max(0, (point.y - image.minY) / image.height)))
    }

    func relative(from position: CGPoint, delta: CGPoint) -> CGPoint {
        let size = imageSize
        return CGPoint(x: min(1, max(0, position.x + delta.x / max(1, size.width))),
                       y: min(1, max(0, position.y + delta.y / max(1, size.height))))
    }
}

struct RemotePointer {
    enum Action { case move, down, up, click }
    private(set) var position = CGPoint(x: 0.5, y: 0.5)
    private var last: CGPoint?

    mutating func release() { last = nil }

    mutating func send(_ point: CGPoint, button: Int, action: Action, following: [[String: Any]] = [], submit: ([[String: Any]]) -> Bool) -> Bool {
        let location = CGPoint(x: (point.x * 65535).rounded(), y: (point.y * 65535).rounded())
        if action == .move, following.isEmpty, last == location { return true }
        var batch: [[String: Any]] = [["type": "move", "x": Int(location.x), "y": Int(location.y)]]
        if action == .down || action == .click { batch.append(["type": "button", "button": button, "down": true]) }
        if action == .up || action == .click { batch.append(["type": "button", "button": button, "down": false]) }
        batch.append(contentsOf: following)
        guard submit(batch) else { last = nil; return false }
        position = point
        last = location
        return true
    }
}
