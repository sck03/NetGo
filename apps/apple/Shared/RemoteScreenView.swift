import SwiftUI
import UIKit

struct ScreenView: UIViewRepresentable {
    let viewer: RemoteViewer
    func makeUIView(context: Context) -> Screen { let value = Screen(); value.viewer = viewer; value.layer.addSublayer(viewer.media.layer); return value }
    func updateUIView(_ view: Screen,context: Context) { view.viewer = viewer }
    final class Screen: RemoteTouchInput {
        override func layoutSubviews() { super.layoutSubviews(); viewer?.media.layer.frame = bounds }
    }
}
