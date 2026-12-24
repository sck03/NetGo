import SwiftUI
import AppKit
import NetGoApple

@main struct NetGoApp: App {
#if NETGO_REMOTE_ONLY
    @StateObject private var model = ClientModel(remoteOnly:true)
    private let remoteOnly=true
#else
    @StateObject private var model = ClientModel()
    private let remoteOnly=false
    private let runtime = DesktopRuntime()
#endif
    var body: some Scene {
        WindowGroup {
            ClientView(model:model,remoteOnly:remoteOnly).frame(minWidth:560,minHeight:560)
                .onAppear {
#if NETGO_REMOTE_ONLY
                    if CommandLine.arguments.contains("--smoke") {DispatchQueue.main.asyncAfter(deadline:.now()+2){NSApplication.shared.terminate(nil)}}
#else
                    runtime.attach(model)
#endif
                }
                .onDisappear {
                    model.stopViewer()
                    if model.directSharing || !model.unattended { model.stopSharing(suspend:false) }
                }
        }.defaultSize(width:640,height:700)
    }
}
