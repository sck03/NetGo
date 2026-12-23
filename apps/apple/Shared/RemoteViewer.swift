import Foundation
import NetGoApple

// Process-local identity, never derived from a site credential.
final class DirectDevice {
    let identity = ng_direct_identity_create(nil, 0)
    var code: String { guard let ptr = ng_direct_public_code(identity) else { return "" }; return String(cString: ptr) }
    func invitation(for address: String, mapping: String) -> String? {
        guard !address.isEmpty, !address.utf8.contains(0), !mapping.utf8.contains(0) else { return nil }
        var text = [CChar](repeating: 0, count: Int(NG_DIRECT_INVITATION_SIZE))
        let result = text.withUnsafeMutableBufferPointer { buffer in
            ng_direct_make_invitation(identity, address, UInt16(NG_DIRECT_PORT), mapping, buffer.baseAddress, buffer.count)
        }
        return result == 0 ? String(cString: text) : nil
    }
    func destination(_ invitation: String) -> String? {
        guard !invitation.utf8.contains(0), invitation.utf8.count < Int(NG_DIRECT_INVITATION_SIZE) else { return nil }
        var text = [CChar](repeating: 0, count: 46)
        let result = text.withUnsafeMutableBufferPointer { buffer in
            ng_direct_invitation_address(identity, invitation, buffer.baseAddress, buffer.count)
        }
        return result == 0 ? String(cString: text) : nil
    }
    deinit { ng_direct_identity_destroy(identity) }
}

final class RemoteViewer {
    var ended: (@MainActor () -> Void)?
    static let textLimit = Int(ng_remote_input_text_limit())
    let media = MediaPlayer()
    init() { media.audioUnavailable = { [weak self] in DispatchQueue.main.async { self?.changed?("音频设备不可用，继续显示画面") } } }
    private let lock = NSLock()
    private var running = false
    private var generation: UInt64 = 0
    private var sessionGeneration: UInt64 = 0
    private func current(_ epoch:UInt64)->Bool {lock.lock();defer {lock.unlock()};return generation==epoch}
    private var width: UInt32 = 640, height: UInt32 = 360
    private let inputs = ng_remote_input_create()
    deinit { ng_remote_input_destroy(inputs) }
    private var client: OpaquePointer?
    private var sitePointer: UnsafeMutablePointer<CChar>?
    private var hostPointer: UnsafeMutablePointer<CChar>?
    private let queue = DispatchQueue(label: "org.netgo.viewer")
    var control: RemoteControl?
    private var sessionControl: RemoteControl?
    private var isRunning: Bool { lock.lock(); defer { lock.unlock() }; return running }
    var changed: (@MainActor (String) -> Void)?
    // Retired transfers still release their resources, but cannot update UI.
    var event: (@MainActor ([String:Any], Bool) -> Void)?
    var permissionsChanged: (@MainActor (UInt32) -> Void)?
    private(set) var site = ""
    private(set) var capabilities: UInt32 = 0

    func start(site: String, host: String, requestedCapabilities: UInt32, direct: DirectDevice? = nil) {
        stop(); let selectedControl = control
        lock.lock(); let requested = generation; lock.unlock()
        queue.async { [self] in
            lock.lock(); guard generation == requested else { lock.unlock(); return }; running = true; media.start(); ng_remote_input_clear(inputs); lock.unlock()
            self.site = site; sessionGeneration=requested;sessionControl = selectedControl
            sitePointer = strdup(site); hostPointer = strdup(host)
            var options = ng_remote_client_options()
            options.struct_size = UInt32(MemoryLayout<ng_remote_client_options>.size); options.abi_version = UInt32(NG_REMOTE_CLIENT_ABI)
            options.site_id = UnsafePointer(sitePointer); options.host_id = UnsafePointer(hostPointer)
            options.capabilities = requestedCapabilities; options.context = Unmanaged.passUnretained(self).toOpaque()
            options.active = { ctx in let v = Unmanaged<RemoteViewer>.fromOpaque(ctx!).takeUnretainedValue(); v.lock.lock(); defer { v.lock.unlock() }; return v.running ? 1 : 0 }
            options.control = { ctx, method, path, body, key, out, capacity, length in
                let v = Unmanaged<RemoteViewer>.fromOpaque(ctx!).takeUnretainedValue()
                return remoteControlReply(output: out, capacity: capacity, length: length) {
                    try v.call(String(cString: method!),String(cString: path!),String(cString: body!),String(cString: key!))
                }
            }
            options.sign = { ctx, message, size, signature in
                let v = Unmanaged<RemoteViewer>.fromOpaque(ctx!).takeUnretainedValue()
                do {
                    let body = try v.json(["Site":v.site,"Message":Data(bytes:message!,count:size).base64url])
                    let result = try v.sessionControl?("LOCAL_SIGN","",body,"",{ v.isRunning }) ?? ""
                    guard let object = try JSONSerialization.jsonObject(with: Data(result.utf8)) as? [String:Any], let text = object["signature"] as? String, let data = Data(base64url:text), data.count == 64 else { return -1 }
                    data.withUnsafeBytes { memcpy(signature!,$0.baseAddress!,64) }; return 0
                } catch { return -1 }
            }
            options.input = { ctx, output, capacity, length in
                let v = Unmanaged<RemoteViewer>.fromOpaque(ctx!).takeUnretainedValue()
                return ng_remote_input_read(v.inputs, output, capacity, length)
            }
            options.format = { ctx, width, height, _, caps in let v = Unmanaged<RemoteViewer>.fromOpaque(ctx!).takeUnretainedValue(); v.lock.lock(); v.width = width; v.height = height; v.capabilities = caps; let epoch=v.sessionGeneration; v.lock.unlock(); DispatchQueue.main.async { if v.current(epoch) { v.permissionsChanged?(caps) } }; return 0 }
            options.video = { ctx, bytes, size, time in Unmanaged<RemoteViewer>.fromOpaque(ctx!).takeUnretainedValue().media.video(UnsafeRawBufferPointer(start:bytes,count:size),time:time) }
            options.audio = { ctx, bytes, size in Unmanaged<RemoteViewer>.fromOpaque(ctx!).takeUnretainedValue().media.audio(Data(bytes:bytes!,count:size)) ? 0 : -1 }
            options.event = { ctx,json in
                let v=Unmanaged<RemoteViewer>.fromOpaque(ctx!).takeUnretainedValue()
                if let data=String(cString:json!).data(using:.utf8),let object=(try? JSONSerialization.jsonObject(with:data)) as? [String:Any] {
                    let epoch=v.sessionGeneration
                    DispatchQueue.main.async {
                        let current = v.current(epoch) && v.isRunning
                        if current || (["upload","download"].contains(object["action"] as? String ?? "") && object["done"] as? Bool==true) { v.event?(object,current) }
                    }
                }
            }
            options.status = { ctx, code in
                let v = Unmanaged<RemoteViewer>.fromOpaque(ctx!).takeUnretainedValue()
                let code = String(cString:code!), epoch = v.sessionGeneration
                DispatchQueue.main.async { if v.current(epoch){v.changed?(remoteAccessMessage(code))} }
            }
            var created: OpaquePointer?
            let result: Int32
            if let direct {
                result = host.withCString { ng_direct_client_create(&options, direct.identity, $0, &created) }
            } else { result = ng_remote_client_create(&options, &created) }
            if result == 0, let created = created {
                lock.lock(); client = created; if !running { ng_remote_client_cancel(created) }; lock.unlock()
                _ = ng_remote_client_run(created)
                lock.lock(); client = nil; lock.unlock(); ng_remote_client_destroy(created)
            } else {
                DispatchQueue.main.async { if self.current(requested) { self.changed?("无法连接，请检查邀请或主机信息") } }
            }
            lock.lock(); client = nil; running = false; capabilities = 0; lock.unlock()
            let ended=sessionGeneration
            DispatchQueue.main.async { if self.current(ended) { self.permissionsChanged?(0); self.ended?() } }
            free(sitePointer); free(hostPointer); sitePointer = nil; hostPointer = nil; media.stop()
        }
    }
    private func call(_ method: String,_ path: String,_ body: String,_ key: String) throws -> String {
        guard let control = sessionControl else { throw NSError(domain:"NetGo",code:1) }
        let active = remoteControlActivity(method, path, body) { [self] in isRunning }
        if method == "CONTEXT" { return try control("LOCAL_CONTEXT","",try json(["Site":site]),"",active) }
        return try control("LOCAL_CALL","",try json(["Site":site,"Method":method,"Path":path,"Body":(try? JSONSerialization.jsonObject(with:Data(body.utf8))) ?? NSNull(),"Idempotency":key]),"",active)
    }
    private func json(_ value: Any) throws -> String { String(decoding:try JSONSerialization.data(withJSONObject:value),as:UTF8.self) }
    @discardableResult func input(_ event: Any) -> Bool {
        lock.lock(); defer { lock.unlock() }
        guard running, capabilities & 2 != 0, let data = try? JSONSerialization.data(withJSONObject:event) else { return false }
        return data.withUnsafeBytes { bytes in
            ng_remote_input_push(inputs, bytes.baseAddress?.assumingMemoryBound(to: CChar.self), bytes.count) == 0
        }
    }
    func key(_ code: Int) -> Bool {
        let events: [[String:Any]] = [["type":"key","code":code,"down":true],["type":"key","code":code,"down":false]]
        return input(events)
    }
    func pointer(x: CGFloat,y: CGFloat,viewWidth: CGFloat,viewHeight: CGFloat,down: Bool?,button: Int = 1) {
        lock.lock(); let w = CGFloat(width), h = CGFloat(height); lock.unlock()
        let scale = min(viewWidth/max(w,1),viewHeight/max(h,1)), left = (viewWidth-w*scale)/2, top = (viewHeight-h*scale)/2
        guard scale > 0 else { return }
        if down == true && (x < left || x >= left+w*scale || y < top || y >= top+h*scale) { return }
        input(["type":"move","x":UInt32(max(0,min(1,(x-left)/(w*scale)))*65535),"y":UInt32(max(0,min(1,(y-top)/(h*scale)))*65535)])
        if let down = down { input(["type":"button","button":button,"down":down]) }
    }
    @discardableResult func command(_ value:[String:Any]) -> Bool {
        let accepted: Bool = {
            lock.lock();defer { lock.unlock() }
            guard running,let client,let data=try? JSONSerialization.data(withJSONObject:value) else { return false }
            return data.withUnsafeBytes { bytes in ng_remote_client_command(client,bytes.baseAddress?.assumingMemoryBound(to:CChar.self),bytes.count)==0 }
        }()
        if !accepted { DispatchQueue.main.async { self.changed?("操作尚未提交，连接不可用或任务队列已满") } }
        return accepted
    }
    func stop() {
        lock.lock()
        generation &+= 1
        running = false
        capabilities = 0
        if let client { ng_remote_client_cancel(client) }
        lock.unlock()
        media.stop()
    }
}

extension Data {
    var base64url: String { base64EncodedString().replacingOccurrences(of:"+",with:"-").replacingOccurrences(of:"/",with:"_").replacingOccurrences(of:"=",with:"") }
    init?(base64url: String) { var text = base64url.replacingOccurrences(of:"-",with:"+").replacingOccurrences(of:"_",with:"/"); text += String(repeating:"=",count:(4-text.count%4)%4); self.init(base64Encoded:text) }
}
