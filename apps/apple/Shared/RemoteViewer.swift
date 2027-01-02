import Foundation
import NetGoApple

// Owned by the serial start operation. No credentials in the retry target.
private final class AccessBytes: @unchecked Sendable {
    private var data: Data
    init(_ value: String) { data = Data(value.utf8) }
    private func clear() { data.resetBytes(in: data.startIndex..<data.endIndex) }
    deinit { clear() }
    func consume(_ body: (UnsafePointer<UInt8>?, Int) -> Int32) -> Int32 {
        guard !data.isEmpty else { return body(nil, 0) }
        defer { clear() }
        return data.withUnsafeBytes { bytes in
            body(bytes.bindMemory(to: UInt8.self).baseAddress, bytes.count)
        }
    }
}

final class RemoteViewer {
    var drained: (@MainActor (UInt64) -> Void)?
    var ended: (@MainActor (String) -> Void)?
    static let textLimit = Int(ng_remote_input_text_limit())
    let media = MediaPlayer()
    private let lock = NSLock()
    private var running = false
    private var generation: UInt64 = 0
    private var sessionGeneration: UInt64 = 0
    private func current(_ epoch: UInt64) -> Bool { lock.withLock { generation == epoch } }
    private var picture = CGSize.zero
    var pictureSize: CGSize { lock.withLock { picture } }
    private let inputs = ng_remote_input_create()
    deinit { ng_remote_input_destroy(inputs) }
    private var client: OpaquePointer?
    private let queue = DispatchQueue(label: "org.netgo.viewer")
    var control: RemoteRequest?
    private var sessionControl: RemoteRequest?
    private var isRunning: Bool { lock.lock(); defer { lock.unlock() }; return running }
    var changed: (@MainActor (String) -> Void)?
    // Retired transfers still release their resources, but cannot update UI.
    var event: (@MainActor ([String:Any], UInt64, Bool) -> Void)?
    var permissionsChanged: (@MainActor (UInt32) -> Void)?
    var pictureChanged: (@MainActor (CGSize) -> Void)?
    var firstFrame: (@MainActor (UInt64?) -> Void)?
    var audioUnavailable: (@MainActor () -> Void)?
    private var display: UInt64?
    private var site = ""
    private var capabilities: UInt32 = 0
    private var terminalStatus: String?
    private var endMessage = remoteAccessMessage("remote_disconnected")

    // These callbacks arrive serially from run(). Change permissions in place
    // so an audio/input revocation never discards the current picture.
    private func apply(_ bits: UInt32, size: CGSize? = nil) {
        lock.lock()
        guard running else { lock.unlock(); return }
        let previousPicture = picture
        if let size { picture = size }
        let resized = picture != previousPicture
        let effectivePicture = picture
        let previous = capabilities
        capabilities = size == nil ? previous & bits : bits
        let effective = capabilities
        let epoch = sessionGeneration
        let removed = previous & ~effective
        if removed & ClientContract.input != 0 { ng_remote_input_clear(inputs) }
        lock.unlock()
        if removed & ClientContract.audio != 0 { media.disableAudio() }
        if previous != effective || resized {
            DispatchQueue.main.async {
                guard self.current(epoch) else { return }
                if resized { self.pictureChanged?(effectivePicture) }
                if previous != effective { self.permissionsChanged?(effective) }
            }
        }
    }

    private func report(_ message: String) {
        let epoch = sessionGeneration
        DispatchQueue.main.async { if self.current(epoch) { self.changed?(message) } }
    }

    // Native status callbacks are serial. Keep the first specific failure when
    // a transport close follows it, so the recovery screen explains the cause.
    private func status(_ code: String) {
        let message = remoteAccessMessage(code)
        switch code {
        case "remote_connecting", "remote_authorizing", "remote_waiting_consent", "remote_connected": break
        case "remote_closed", "remote_disconnected": endMessage = message
        default:
            if terminalStatus == nil {
                terminalStatus = message == code ? remoteAccessMessage("remote_failed") : message
            }
        }
        report(terminalStatus ?? message)
    }

    func start(site: String, host: String, requestedCapabilities: UInt32, direct: DirectDevice? = nil, password: String = "") -> UInt64 {
        stop()
        let access = AccessBytes(password)
        let selectedControl = control
        let requested = lock.withLock { generation }
        queue.async { [self] in
            lock.lock()
            guard generation == requested else { lock.unlock(); return }
            running = true
            sessionGeneration = requested
            terminalStatus = nil
            endMessage = remoteAccessMessage("remote_disconnected")
            display = nil
            media.start()
            ng_remote_input_clear(inputs)
            lock.unlock()
            self.site = site
            sessionControl = selectedControl
            let sitePointer = strdup(site), hostPointer = strdup(host)
            defer { free(sitePointer); free(hostPointer) }
            var options = ng_remote_client_options()
            options.struct_size = UInt32(MemoryLayout<ng_remote_client_options>.size); options.abi_version = UInt32(NG_REMOTE_CLIENT_ABI)
            options.site_id = UnsafePointer(sitePointer); options.host_id = UnsafePointer(hostPointer)
            options.capabilities = requestedCapabilities
            options.supports_av1 = MediaPlayer.supportsAV1 ? 1 : 0
            options.context = Unmanaged.passUnretained(self).toOpaque()
            options.active = { ctx in
                Unmanaged<RemoteViewer>.fromOpaque(ctx!).takeUnretainedValue().isRunning ? 1 : 0
            }
            options.control = { ctx, method, path, body, key, out, capacity, length in
                let v = Unmanaged<RemoteViewer>.fromOpaque(ctx!).takeUnretainedValue()
                return remoteControlReply(output: out, capacity: capacity, length: length) {
                    try v.call(String(cString: method!),String(cString: path!),String(cString: body!),String(cString: key!))
                }
            }
            options.sign = { ctx, message, size, signature in
                let v = Unmanaged<RemoteViewer>.fromOpaque(ctx!).takeUnretainedValue()
                do {
                    let command = ["operation": "sign_possession", "site": v.site,
                                   "message": Data(bytes: message!, count: size).base64url]
                    guard let result = try v.sessionControl?(command, { v.isRunning }),
                          let object = try JSONSerialization.jsonObject(with: result) as? [String: Any],
                          let text = object["signature"] as? String, let data = Data(base64url: text),
                          data.count == 64 else { return -1 }
                    data.copyBytes(to: signature!, count: 64)
                    return 0
                } catch { return -1 }
            }
            options.input_queue = inputs
            options.format = { ctx, width, height, fps, caps, codec in
                let viewer = Unmanaged<RemoteViewer>.fromOpaque(ctx!).takeUnretainedValue()
                let epoch = viewer.sessionGeneration, source = viewer.display
                let configured = viewer.media.configure(width: width, height: height, fps: fps,
                    codec: codec, display: source) { [weak viewer] in
                    DispatchQueue.main.async {
                        guard let viewer, viewer.current(epoch) else { return }
                        viewer.firstFrame?(source)
                    }
                }
                guard configured else { return -1 }
                viewer.apply(caps, size: CGSize(width: CGFloat(width), height: CGFloat(height)))
                return 0
            }
            options.video = { ctx, bytes, size, time in
                let viewer = Unmanaged<RemoteViewer>.fromOpaque(ctx!).takeUnretainedValue()
                return viewer.media.video(bytes, count: size, time: time)
            }
            options.audio = { ctx, bytes, size in
                let viewer = Unmanaged<RemoteViewer>.fromOpaque(ctx!).takeUnretainedValue()
                switch viewer.media.audio(bytes, count: size) {
                case .accepted: return 0
                case .disabled:
                    let epoch = viewer.sessionGeneration
                    DispatchQueue.main.async { if viewer.current(epoch) { viewer.audioUnavailable?() } }
                    return 0
                case .failed: return -1
                }
            }
            options.event = { ctx, json in
                let viewer = Unmanaged<RemoteViewer>.fromOpaque(ctx!).takeUnretainedValue()
                guard let json,
                      let object = try? JSONSerialization.jsonObject(with: Data(bytes: json, count: strlen(json)))
                        as? [String: Any] else { return }
                let action = object["action"] as? String
                if action == "session.display" {
                    viewer.display = object["display"] as? UInt64
                    return
                }
                if action == "session.permissions" {
                    viewer.apply(object["capabilities"] as? UInt32 ?? ClientContract.view)
                    return
                }
                let epoch = viewer.sessionGeneration
                let finished = (action == "upload" || action == "download") && object["done"] as? Bool == true
                DispatchQueue.main.async {
                    let current = viewer.current(epoch)
                    if current || finished { viewer.event?(object, epoch, current) }
                }
            }
            options.status = { ctx, code in
                let viewer = Unmanaged<RemoteViewer>.fromOpaque(ctx!).takeUnretainedValue()
                viewer.status(String(cString: code!))
            }
            var created: OpaquePointer?
            let result: Int32
            if let direct {
                result = host.withCString { invitation in
                    access.consume { bytes, count in
                        ng_direct_client_create(&options, direct.identity, invitation, bytes, count, &created)
                    }
                }
            } else { result = ng_remote_client_create(&options, &created) }
            if result == 0, let created = created {
                lock.lock(); client = created; if !running { ng_remote_client_cancel(created) }; lock.unlock()
                _ = ng_remote_client_run(created)
                lock.lock(); client = nil; lock.unlock(); ng_remote_client_destroy(created)
            } else {
                let message = "无法连接，请检查邀请或主机信息"
                terminalStatus = message
                report(message)
            }
            lock.withLock {
                running = false
                capabilities = 0
                picture = .zero
            }
            media.stop()
            sessionControl = nil
            let reason = terminalStatus ?? endMessage
            DispatchQueue.main.async {
                self.drained?(requested)
                if self.current(requested) { self.permissionsChanged?(0); self.ended?(reason) }
            }
        }
        return requested
    }
    private func call(_ method: String, _ path: String, _ body: String, _ key: String) throws -> Data {
        guard let control = sessionControl else { throw NSError(domain: "NetGo", code: 1) }
        let active = remoteControlActivity(method, path, body) { [self] in isRunning }
        if method == "CONTEXT" { return try control(["operation": "remote_context", "site": site], active) }
        return try control(["operation": "remote_command", "site": site, "method": method, "path": path,
                            "body": body, "idempotency": key], active)
    }
    @MainActor lazy var input = RemoteInputFocus { [weak self] in self?.enqueueInput($0) ?? false }
    private func enqueueInput(_ event: Any) -> Bool {
        lock.lock(); defer { lock.unlock() }
        guard running, capabilities & ClientContract.input != 0, let data = try? JSONSerialization.data(withJSONObject:event) else { return false }
        return data.withUnsafeBytes { bytes in
            ng_remote_input_push(inputs, bytes.baseAddress?.assumingMemoryBound(to: CChar.self), bytes.count) == 0
        }
    }
    @MainActor func key(_ codes: [Int]) -> Bool {
        input.send(RemoteKeys.chord(codes))
    }
    @discardableResult func command(_ value:[String:Any]) -> Bool {
        let accepted: Bool = {
            lock.lock();defer { lock.unlock() }
            guard running,let client,let data=try? JSONSerialization.data(withJSONObject:value) else { return false }
            return data.withUnsafeBytes { bytes in ng_remote_client_command(client,bytes.baseAddress?.assumingMemoryBound(to:CChar.self),bytes.count)==0 }
        }()
        if !accepted {
            let epoch = lock.withLock { generation }
            DispatchQueue.main.async { if self.current(epoch) { self.changed?("操作尚未提交，连接不可用或任务队列已满") } }
        }
        return accepted
    }
    func stop() {
        lock.lock()
        generation &+= 1
        running = false
        capabilities = 0
        picture = .zero
        if let client { ng_remote_client_cancel(client) }
        lock.unlock()
        media.stop()
    }
}

extension Data {
    var base64url: String { base64EncodedString().replacingOccurrences(of:"+",with:"-").replacingOccurrences(of:"/",with:"_").replacingOccurrences(of:"=",with:"") }
    init?(base64url: String) { var text = base64url.replacingOccurrences(of:"-",with:"+").replacingOccurrences(of:"_",with:"/"); text += String(repeating:"=",count:(4-text.count%4)%4); self.init(base64Encoded:text) }
}
