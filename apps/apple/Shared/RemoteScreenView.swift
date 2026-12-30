import SwiftUI
import UIKit

struct ScreenView: UIViewRepresentable {
    let viewer: RemoteViewer
    let pictureSize: CGSize
    let input: Bool
    let trackpad: Bool
    let platform: RemotePlatform
    @Binding var rightClickPending: Bool
    let pointerSensitivity: Double
    let scrollSensitivity: Double
    @Binding var zoom: CGFloat

    func makeUIView(context: Context) -> Screen {
        let screen = Screen()
        screen.viewer = viewer
        viewer.input.attach(screen)
        screen.layer.addSublayer(viewer.media.layer)
        return screen
    }

    static func dismantleUIView(_ view: Screen, coordinator: ()) {
        view.viewer?.input.detach(view)
        view.viewer = nil
    }

    func updateUIView(_ view: Screen, context: Context) {
        view.platform = platform
        view.takeRightClick = {
            guard rightClickPending else { return false }
            rightClickPending = false
            return true
        }
        view.zoomChanged = { zoom = $0 }
        view.configure(trackpad: trackpad, zoom: zoom, input: input,
                       pointer: pointerSensitivity, scroll: scrollSensitivity, picture: pictureSize)
    }
    final class Screen: RemoteTouchInput {
        override func layoutSubviews() {
            super.layoutSubviews()
            let frame = viewport.layerFrame
            guard let layer = viewer?.media.layer, layer.superlayer === self.layer, layer.frame != frame else { return }
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            layer.frame = frame
            CATransaction.commit()
        }
    }
}
