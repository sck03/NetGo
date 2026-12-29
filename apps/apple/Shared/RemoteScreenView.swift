import SwiftUI
import UIKit

struct ScreenView: UIViewRepresentable {
    let viewer: RemoteViewer
    let input: Bool
    let trackpad: Bool
    @Binding var zoom: CGFloat

    func makeUIView(context: Context) -> Screen {
        let screen = Screen()
        screen.viewer = viewer
        screen.layer.addSublayer(viewer.media.layer)
        return screen
    }

    func updateUIView(_ view: Screen, context: Context) {
        view.zoomChanged = { zoom = $0 }
        view.configure(trackpad: trackpad, zoom: zoom, input: input)
    }
    final class Screen: RemoteTouchInput {
        override func layoutSubviews() {
            super.layoutSubviews()
            let frame = viewport.layerFrame
            guard let layer = viewer?.media.layer, layer.frame != frame else { return }
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            layer.frame = frame
            CATransaction.commit()
        }
    }
}
