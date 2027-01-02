import SwiftUI

typealias RemotePicture = PictureSettings

struct RemotePictureSettings: View {
    @ObservedObject var model: ClientModel
    private let labels = ["自动", "流畅", "均衡", "高清", "高帧率"]
    private func label(_ quality: Int) -> String {
        labels.indices.contains(quality) ? labels[quality] : "等待连接"
    }
    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Menu(model.picturePending ? "正在调整画面…" : "画面质量 · \(model.picture.map { label($0.quality) } ?? "等待连接")") {
                ForEach(labels.indices, id: \.self) { quality in
                    Button(labels[quality]) { model.configurePicture(quality: quality) }
                }
            }.disabled(model.picture == nil || model.picturePending || model.targetDisplay != nil)
            if let settings = model.picture {
                if settings.quality == 0 {
                    Text("自动调节 · 当前\(label(settings.activeQuality))").font(.caption).foregroundStyle(.secondary)
                }
                if settings.canSwitchDisplay && settings.displays.count > 1 && model.remoteCapabilities & ClientContract.input != 0 {
                    Menu(model.targetDisplay == nil ? "切换远程屏幕" : "正在切换屏幕…") {
                        ForEach(Array(settings.displays.enumerated()), id: \.element.id) { index, display in
                            Button("\(settings.display == display.id ? "✓ " : "")屏幕 \(index + 1) · \(display.width)×\(display.height)") {
                                model.configurePicture(display: display.id)
                            }.disabled(display.id == settings.display)
                        }
                    }.disabled(model.picturePending || !model.inputReady)
                }
            }
        }.frame(maxWidth: .infinity, alignment: .leading)
    }
}
