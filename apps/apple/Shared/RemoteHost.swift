#if os(macOS)
import Foundation
import AppKit
import NetGoApple

final class RemoteHost {
    private let lock = NSLock()
    private let queue = DispatchQueue(label:"org.netgo.host")
    private var handle: OpaquePointer?
    private var running = false
    private var generation: UInt64 = 0
    private var media: UnsafeMutableRawPointer?
    private var control: RemoteControl?
    private var site = ""
    private var directDevice: DirectDevice?
    private var workerGeneration: UInt64 = 0
    var changed: (@MainActor (HostEvent) -> Void)?
    @MainActor func start(site: String, unattended: Bool, direct: DirectDevice? = nil, address: String = "", control: RemoteControl? = nil) {
        stop()
        if direct != nil && (!DirectDesktop.available || direct?.identity == nil) {
            changed?(.message("用户桌面未就绪、已锁屏或设备身份不可用，禁止共享")); return
        }
        let capabilities = ng_apple_host_capabilities(1)
        guard capabilities & 1 != 0 else { changed?(.permissionRequired); return }
        lock.lock(); let epoch=generation; lock.unlock()
        queue.async { [self] in
            lock.lock(); guard generation==epoch else { lock.unlock(); return }; running=true; lock.unlock()
            workerGeneration = epoch
            defer { emit(.stopped) }
            self.site=site; self.control=control; self.directDevice=direct; media=ng_apple_host_media_create()
            guard media != nil else { lock.lock();running=false;lock.unlock();self.control=nil;report("无法创建屏幕采集器"); return }
            defer { ng_apple_host_media_destroy(media); media=nil; self.control=nil; self.directDevice=nil; lock.lock(); running=false; lock.unlock() }
            let directFolder=Bundle.main.bundleIdentifier == "org.netgo.remote.mac" ? "NetGoRemote/DirectExchange":"NetGo/DirectExchange"
            let directory=FileManager.default.urls(for:.applicationSupportDirectory,in:.userDomainMask)[0].appendingPathComponent(direct == nil ? "NetGo/Exchange" : directFolder,isDirectory:true)
            do { try FileManager.default.createDirectory(at:directory,withIntermediateDirectories:true,attributes:[.posixPermissions:0o700]) } catch { report("无法创建文件交换目录"); return }
            let sitePointer=strdup(site), name=strdup(Host.current().localizedName ?? "Mac"), platform=strdup("macos"), folder=strdup(directory.path)
            defer { free(sitePointer); free(name); free(platform); free(folder) }
            var o=ng_remote_host_options(); o.struct_size=UInt32(MemoryLayout<ng_remote_host_options>.size);o.abi_version=UInt32(NG_REMOTE_HOST_ABI);o.site_id=UnsafePointer(sitePointer);o.name=UnsafePointer(name);o.platform=UnsafePointer(platform);o.exchange_directory=UnsafePointer(folder);o.capabilities=capabilities;o.unattended=unattended ? 1:0;o.context=Unmanaged.passUnretained(self).toOpaque()
            o.active = { ctx in let h=Unmanaged<RemoteHost>.fromOpaque(ctx!).takeUnretainedValue(); return h.sessionActive ? 1:0 }
            o.control = { ctx,method,path,body,_,output,capacity,length in
                let h=Unmanaged<RemoteHost>.fromOpaque(ctx!).takeUnretainedValue()
                guard let call=h.control else { return -1 }
                return remoteControlReply(output: output, capacity: capacity, length: length) {
                    let verb=String(cString:method!);let value:String
                    let active = remoteControlActivity(verb, String(cString:path!), String(cString:body!)) { h.isRunning }
                    if verb=="CONTEXT" { value=try call("LOCAL_CONTEXT","","","",active) }
                    else { let request:[String:Any] = ["Site":h.site,"Method":verb,"Path":String(cString:path!),"Body":(try? JSONSerialization.jsonObject(with:Data(String(cString:body!).utf8))) ?? NSNull(),"Idempotency":""];let payload=String(decoding:try JSONSerialization.data(withJSONObject:request),as:UTF8.self);value=try call("LOCAL_CALL","",payload,"",active) }
                    return value
                }
            }
            o.consent = { ctx,user,caps,expires in
                let h=Unmanaged<RemoteHost>.fromOpaque(ctx!).takeUnretainedValue()
                guard let user else { return 0 }
                return h.requestConsent(String(cString:user), caps:caps, expires:expires)
            }
            o.open = { ctx,caps,w,h,fps in let host=Unmanaged<RemoteHost>.fromOpaque(ctx!).takeUnretainedValue();return ng_apple_host_media_open(host.media,caps,w,h,fps) }
            o.poll = { ctx,kind,out,capacity,length in let host=Unmanaged<RemoteHost>.fromOpaque(ctx!).takeUnretainedValue();return ng_apple_host_media_poll(host.media,kind,out,capacity,length) }
            o.request_keyframe = { ctx in let host=Unmanaged<RemoteHost>.fromOpaque(ctx!).takeUnretainedValue();guard let media=host.media else { return -1 };return ng_apple_host_media_request_keyframe(media) }
            o.input = { ctx,text,size,active,activity in let host=Unmanaged<RemoteHost>.fromOpaque(ctx!).takeUnretainedValue();return ng_apple_host_media_input(host.media,text,size,active,activity) }
            o.close = { ctx in let host=Unmanaged<RemoteHost>.fromOpaque(ctx!).takeUnretainedValue();ng_apple_host_media_close(host.media) }
            o.clipboard=ng_apple_host_clipboard
            o.status = { ctx,code in let host=Unmanaged<RemoteHost>.fromOpaque(ctx!).takeUnretainedValue();let value=String(cString:code!);if value == "remote_host_waiting" { host.emit(.listening) };let messages=["remote_host_waiting":"桌面共享已开启，等待本机确认连接","remote_host_unattended":"无人值守共享已开启，仅接受站点授权账号","remote_host_connected":"正在共享桌面","remote_host_stopped":"桌面共享已停止"];let hint = ng_apple_host_capabilities(0) & 2 == 0 && value != "remote_host_stopped" ? "；仅查看，允许辅助功能后重新共享可启用键鼠" : "";host.report((messages[value] ?? remoteAccessMessage(value))+hint) }
            var created: OpaquePointer?
            let result: Int32
            if let direct {
                result = address.withCString { ng_direct_host_create(&o, direct.identity, $0, UInt16(NG_DIRECT_PORT), &created) }
            } else { result = ng_remote_host_create(&o, &created) }
            guard result == 0, let created else { report("无法启动桌面共享");return }
            lock.lock();handle=created;if !running { ng_remote_host_cancel(created) };lock.unlock();_ = ng_remote_host_run(created);lock.lock();handle=nil;lock.unlock();ng_remote_host_destroy(created)
        }
    }
    private var sessionActive: Bool { isRunning && (directDevice == nil || DirectDesktop.available) }
    private func requestConsent(_ peer: String, caps: UInt32, expires: UnsafeMutablePointer<Int64>?) -> Int32 {
        expires?.pointee = 0
        guard sessionActive else { return 0 }
        if let device=directDevice, device.permits(peer, caps:caps, expiry:expires) { return sessionActive ? 1:0 }
        let device=directDevice
        let reply=HostConsent()
        let account=(device == nil ? "站点账号 " : "请核对直连设备码：") + peer
        DispatchQueue.main.async {
            reply.lock.lock();let expired=reply.expired;reply.lock.unlock()
            guard !expired else { reply.done.signal();return }
            let alert=NSAlert();alert.messageText="是否允许远程连接？"
            alert.informativeText="\(account) 申请访问桌面。权限：\(caps & 2 != 0 ? "键鼠控制，" : "")\(caps & 4 != 0 ? "系统声音，" : "")\(caps & 8 != 0 ? "剪贴板，" : "")\(caps & 16 != 0 ? "上传，" : "")\(caps & 32 != 0 ? "下载，" : "")屏幕查看。"
            alert.addButton(withTitle:"拒绝");alert.addButton(withTitle:device == nil ? "允许" : "仅允许本次")
            if device != nil {
                for days in [1,7,30] { alert.addButton(withTitle:"此设备免确认 \(days) 天") }
                alert.informativeText += " 保存授权会替换该设备原权限，并关闭登录恢复；15 秒未确认将拒绝。"
            }
            reply.alert=alert
            guard let window=NSApp.windows.first else { reply.done.signal();return }
            alert.beginSheetModal(for:window) { response in
                let choice=response.rawValue
                reply.lock.lock()
                reply.allowed = choice >= NSApplication.ModalResponse.alertSecondButtonReturn.rawValue &&
                    choice <= NSApplication.ModalResponse.alertSecondButtonReturn.rawValue + (device == nil ? 0:3) && !reply.expired
                reply.days = choice == 1002 ? 1 : choice == 1003 ? 7 : choice == 1004 ? 30:0
                reply.lock.unlock();reply.done.signal()
            }
        }
        let deadline = DispatchTime.now() + .seconds(15)
        while DispatchTime.now()<deadline && sessionActive {
            if reply.done.wait(timeout:.now()+0.1) != .success { continue }
            reply.lock.lock();let allowed=reply.allowed;let days=reply.days;reply.lock.unlock()
            guard allowed && sessionActive else { return 0 }
            if let device, days != 0 {
                do { try device.remember(peer,caps:caps,days:days);emit(.trustedChanged) }
                catch { report(error.localizedDescription+"；本次连接已拒绝");return 0 }
                return device.permits(peer,caps:caps,expiry:expires) && sessionActive ? 1:0
            }
            return 1
        }
        reply.lock.lock();reply.expired=true;reply.lock.unlock()
        DispatchQueue.main.async {
            if let alert=reply.alert,let parent=alert.window.sheetParent { parent.endSheet(alert.window,returnCode:.alertFirstButtonReturn) }
        }
        return 0
    }
    private func report(_ text: String) { emit(.message(text)) }
    private func emit(_ event: HostEvent) {
        let epoch = workerGeneration
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.lock.lock(); let current = self.generation == epoch; self.lock.unlock()
            if current { self.changed?(event) }
        }
    }
    var isRunning:Bool {lock.lock();defer {lock.unlock()};return running}
    func stop() { lock.lock();generation &+= 1;running=false;if let handle { ng_remote_host_cancel(handle) };lock.unlock() }
}
private final class HostConsent {
    let lock=NSLock()
    let done=DispatchSemaphore(value:0)
    var allowed=false,expired=false
    var days: UInt32=0
    var alert:NSAlert?
}
#endif
