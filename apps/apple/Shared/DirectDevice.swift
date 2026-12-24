import Foundation
import Security
import NetGoApple
#if os(macOS)
import ServiceManagement
import CoreGraphics
import Darwin
#endif

struct DirectGrant: Decodable, Equatable {
    let caps: UInt32
    let issued: Int64
    let expires: Int64
}
struct DirectState: Decodable {
    let host: String
    let devices: [String: DirectGrant]
    let resume: String
    let mapping: String
}
struct DirectGrantItem: Identifiable, Equatable {
    let code: String
    let grant: DirectGrant
    var id: String { code }
    var description: String {
        let options: [(UInt32,String)] = [(2,"键鼠"),(4,"声音"),(8,"剪贴板"),(16,"上传"),(32,"下载")]
        let permissions = (["观看"] + options.filter { grant.caps & $0.0 != 0 }.map { $0.1 }).joined(separator:"、")
        return "权限："+permissions+"；到期："+Date(timeIntervalSince1970:TimeInterval(grant.expires)).formatted()
    }
}

private enum DirectKeychain {
    static var service: String {Bundle.main.bundleIdentifier == "org.netgo.remote.mac" ? "org.netgo.remote.device.v1" : "org.netgo.direct.device.v1"}
    static func query(_ name: String) throws -> [String: Any] {
        guard ["direct-v1/identity", "direct-v3/approved-devices"].contains(name) else {
            throw NSError(domain: "NetGo.Direct", code: -1)
        }
        return [kSecClass as String: kSecClassGenericPassword,
                kSecAttrService as String: service, kSecAttrAccount as String: name,
                kSecAttrSynchronizable as String: false]
    }
    static func read(_ name: String) throws -> Data {
        var query = try self.query(name)
        query[kSecReturnData as String] = true
        query[kSecMatchLimit as String] = kSecMatchLimitOne
        var result: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        if status == errSecItemNotFound { return Data() }
        guard status == errSecSuccess, let value = result as? Data else {
            throw NSError(domain: NSOSStatusErrorDomain, code: Int(status))
        }
        return value
    }
    static func write(_ name: String, _ value: Data) throws {
        var query = try self.query(name)
        if value.isEmpty {
            let status = SecItemDelete(query as CFDictionary)
            guard status == errSecSuccess || status == errSecItemNotFound else {
                throw NSError(domain: NSOSStatusErrorDomain, code: Int(status))
            }
            return
        }
        let attributes: [String: Any] = [kSecValueData as String: value,
                                       kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly]
        // Never overwrite an identity another initializer has just published.
        var status = name == "direct-v1/identity" ? errSecItemNotFound : SecItemUpdate(query as CFDictionary, attributes as CFDictionary)
        if status == errSecItemNotFound {
            query.merge(attributes) { _, new in new }
            status = SecItemAdd(query as CFDictionary, nil)
        }
        guard status == errSecSuccess else { throw NSError(domain: NSOSStatusErrorDomain, code: Int(status)) }
    }
}

// Shared identity/grant rules; Keychain is the only Apple storage adapter.
final class DirectDevice {
    private(set) var policy: OpaquePointer?
    private(set) var error = ""
    var identity: OpaquePointer? { ng_direct_device_identity(policy) }
    var code: String { guard let ptr = ng_direct_public_code(identity) else { return "" }; return String(cString: ptr) }
    init() {
        var options = ng_direct_device_options()
        options.struct_size = UInt32(MemoryLayout<ng_direct_device_options>.size)
        options.abi_version = UInt32(NG_DIRECT_DEVICE_ABI)
        options.read = { _, name, output, capacity, size in
            guard let name, let output, let size else { return -1 }
            do {
                var value = try DirectKeychain.read(String(cString: name))
                defer { if !value.isEmpty { value.resetBytes(in: 0..<value.count) } }
                guard value.count <= capacity else { return -1 }
                if !value.isEmpty { value.copyBytes(to: output, count: value.count) }
                size.pointee = value.count
                return 0
            } catch { return -1 }
        }
        options.write = { _, name, bytes, size in
            guard let name else { return -1 }
            do {
                var value = size == 0 ? Data() : Data(bytes: bytes!, count: size)
                defer { if !value.isEmpty { value.resetBytes(in: 0..<value.count) } }
                try DirectKeychain.write(String(cString: name), value)
                return 0
            } catch { return -1 }
        }
#if os(macOS)
        options.startup = { _, enabled in
            do { try DirectStartup.configure(enabled != 0); return 0 } catch { return -1 }
        }
#endif
        var created: OpaquePointer?
        if ng_direct_device_create(&options, &created) == 0 { policy = created }
        else { error = "设备身份或授权存储不可用，直连已禁用。请解锁并检查钥匙串；身份不会自动重置。" }
    }
    func state() -> DirectState? {
        guard policy != nil else { return nil }
        var text = [CChar](repeating: 0, count: Int(NG_DIRECT_DEVICE_SNAPSHOT_SIZE))
        var size = 0
        let result = text.withUnsafeMutableBufferPointer { ng_direct_device_snapshot(policy, $0.baseAddress, $0.count, &size) }
        guard result == 0 else { return nil }
        return try? JSONDecoder().decode(DirectState.self, from: Data(text.prefix(size).map { UInt8(bitPattern: $0) }))
    }
    func invitation(for address: String, mapping: String) -> String? {
        guard identity != nil, !address.isEmpty, !address.utf8.contains(0), !mapping.utf8.contains(0) else { return nil }
        var text = [CChar](repeating: 0, count: Int(NG_DIRECT_INVITATION_SIZE))
        let result = text.withUnsafeMutableBufferPointer {
            ng_direct_make_invitation(identity, address, UInt16(NG_DIRECT_PORT), mapping, $0.baseAddress, $0.count)
        }
        return result == 0 ? String(cString: text) : nil
    }
    func destination(_ invitation: String) -> String? {
        guard identity != nil, !invitation.utf8.contains(0), invitation.utf8.count < Int(NG_DIRECT_INVITATION_SIZE) else { return nil }
        var text = [CChar](repeating: 0, count: 46)
        let result = text.withUnsafeMutableBufferPointer { ng_direct_invitation_address(identity, invitation, $0.baseAddress, $0.count) }
        return result == 0 ? String(cString: text) : nil
    }
    func permits(_ peer: String, caps: UInt32, expiry: UnsafeMutablePointer<Int64>?) -> Bool {
        ng_direct_device_permits(policy, peer, caps, expiry) == 1
    }
    func remember(_ peer: String, caps: UInt32, days: UInt32) throws {
        try checked(ng_direct_device_remember(policy, peer, caps, days))
    }
    func revoke(_ peer: String) throws { try checked(ng_direct_device_revoke(policy, peer)) }
    func expire() throws { let result=ng_direct_device_expire(policy); if result<0 { try checked(result) } }
    func setResume(_ address: String, mapping: String) throws { try checked(ng_direct_device_set_resume(policy, address, mapping)) }
    private func checked(_ result: Int32) throws {
        guard result == 0 else { throw NSError(domain: "NetGo.Direct", code: Int(result), userInfo:
            [NSLocalizedDescriptionKey: result == NG_DIRECT_DEVICE_LIMIT ? "已达 12 台设备上限，请先撤销旧授权" : "授权或登录恢复保存失败，请检查存储、本机 IP 和系统登录项"]) }
    }
    deinit { ng_direct_device_destroy(policy) }
}

#if os(macOS)
enum DirectStartup {
    static var requested: Bool { UserDefaults.standard.bool(forKey: "directResumeRequested") }
    static var registered: Bool { SMAppService.mainApp.status == .enabled }
    static func configure(_ enabled: Bool) throws {
        let service = SMAppService.mainApp
        if enabled {
            if service.status != .enabled && service.status != .requiresApproval { try service.register() }
            guard service.status == .enabled || service.status == .requiresApproval else {
                throw NSError(domain: "NetGo.Direct", code: -4)
            }
        }
        UserDefaults.standard.set(enabled, forKey: "directResumeRequested")
        if !enabled && !UserDefaults.standard.bool(forKey: "remoteUnattended") &&
            (service.status == .enabled || service.status == .requiresApproval) { try service.unregister() }
    }
}
enum DirectDesktop {
    static var available: Bool {
        guard let dictionary = CGSessionCopyCurrentDictionary() as? [String: Any] else { return false }
        return dictionary[kCGSessionOnConsoleKey as String] as? Bool == true &&
            dictionary[kCGSessionLoginDoneKey as String] as? Bool == true &&
            dictionary["CGSSessionScreenIsLocked"] as? Bool != true &&
            (dictionary[kCGSessionUserIDKey as String] as? NSNumber)?.uint32Value == getuid()
    }
    static func addressAvailable(_ address: String) -> Bool {
        var list: UnsafeMutablePointer<ifaddrs>?
        guard getifaddrs(&list) == 0 else { return false }
        defer { freeifaddrs(list) }
        var item = list
        while let current = item {
            defer { item = current.pointee.ifa_next }
            guard let socket = current.pointee.ifa_addr, socket.pointee.sa_family == UInt8(AF_INET) || socket.pointee.sa_family == UInt8(AF_INET6) else { continue }
            var text = [CChar](repeating: 0, count: Int(NI_MAXHOST))
            let result = text.withUnsafeMutableBufferPointer {
                getnameinfo(socket, socklen_t(socket.pointee.sa_len), $0.baseAddress, socklen_t($0.count), nil, 0, NI_NUMERICHOST)
            }
            if result == 0 &&
                String(cString: text) == address { return true }
        }
        return false
    }
}
#endif
