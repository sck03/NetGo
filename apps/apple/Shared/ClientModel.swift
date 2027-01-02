import Foundation
import SwiftUI
import NetGoApple

@MainActor final class ClientModel: ObservableObject {
    @Published var sites: [SiteItem] = []
    @Published var selected = "" {
        didSet {
            guard selected != oldValue else { return }
            replaceSessions = false
            remember = false
            internet = false
            alias = ""
            password = ""
            if oldValue.isEmpty { invalidate() } else { disconnect() }
        }
    }
    @Published var remember = false
    @Published var forgetting = false
    @Published var replaceSessions = false
    @Published var alias = ""
    @Published var password = ""
    @Published var message = "未连接"
    @Published var internet = false
    @Published var confirmTrust = false
    @Published var importSummary = ""
    @Published var trustChanged = false
    var pendingImport: SiteItem?
    var importGeneration: UInt64 = 0

    let directory = HostDirectory()
    var epoch: UInt64 = 0
    var refreshEpoch: UInt64?
    var sessionLease: String?
    var systemPhase: (() -> SystemTunnelPhase)?
    @Published var phase = SystemTunnelPhase.offline
    @Published var snapshot: SiteSnapshot?
    var connectionSummary = ""
    var connected: Bool { phase != .offline }
    var remoteReady: Bool { directory.access != nil }
    var traffic: SiteSnapshot.Traffic? {
        guard phase == .online, let snapshot, snapshot.active else { return nil }
        return snapshot.data
    }
    var request: RemoteRequest?
    var remoteRequest: RemoteRequest?
    var connectAction: ((SiteLogin) -> Void)?
    var disconnectAction: (() -> Void)?
    var timer: Timer?

    let viewer = RemoteViewer()
    let textInput = RemoteTextInput()
    let queue = TransferQueue(downloads: RemoteDownloads(fileNameValid: { name in
        name.withCString { ng_remote_file_name_valid($0, name.utf8.count) } == 1
    }))
    @Published var transfers = RemoteTransferAccess()
    var remoteCapabilities: UInt32 { transfers.capabilities }
    @Published private(set) var directDevice = DirectDevice()
    func retryDirectIdentity() {
        if directDevice.policy == nil { directDevice=DirectDevice() }
    }
    struct DirectRequest {
        var invite = ""
        var permissions = ClientContract.defaultPermissions
        var platform = RemotePlatform.windows
    }
    @Published var directDraft = DirectRequest()
    @Published var recentDirect = [DirectRequest]()
    enum ViewerSource { case direct, site }
    struct ViewerTarget {
        let source: ViewerSource
        let site: String
        let host: String
        var permissions: UInt32
        let control: RemoteRequest?
        let direct: DirectDevice?
        var platform = RemotePlatform.windows
        var usedPassword = false
    }
    var viewerTarget: ViewerTarget?
    @Published var viewerSource: ViewerSource?
    @Published var viewerEnded = false
    @Published var viewerMessage = ""
    @Published var keyboardPlatform = RemotePlatform.windows
    var viewing: Bool { viewerSource != nil }
    var viewingHost: String?
    @Published var videoStats = ""
    @Published var remotePictureSize = CGSize.zero
    @Published var picture: RemotePicture?
    @Published var picturePending = false
    @Published var targetDisplay: UInt64?
    @Published var hasFrame = false
    @Published var inputConfirmed = false
    @Published var inputFailure = ""
    @Published var remoteVisible = false
    @Published var rightClickPending = false
    @Published var muted = false
    @Published var audioUnavailable = false
    var inputReady: Bool {
        remoteVisible && hasFrame && targetDisplay == nil && !viewerEnded && remoteCapabilities & ClientContract.input != 0
    }

    init() {
        let defaults = UserDefaults.standard
        let ids = defaults.dictionary(forKey: "siteImportIDs") ?? [:]
        let trusted = Set(defaults.stringArray(forKey: "trustedSites") ?? [])
        sites = (defaults.stringArray(forKey: "sites") ?? []).compactMap { raw in
            let data = Data(raw.utf8)
            guard let object = try? JSONSerialization.jsonObject(with: data) as? [String:Any],
                  let id = object["ID"] as? String else { return nil }
            let usable = Self.validProfile(data)
            return SiteItem(id: id, name: usable ? (object["Name"] as? String ?? id) : id, raw: raw,
                            importID: ids[id] as? String ?? UUID().uuidString, trusted: trusted.contains(id),
                            requiresImport: !usable)
        }
        let saved = defaults.string(forKey: "remoteSite")
        selected = sites.first { $0.id == saved }?.id ?? sites.first?.id ?? ""
        bindViewer()
    }
}
