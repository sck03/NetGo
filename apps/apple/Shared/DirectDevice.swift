import Foundation
import Security
import NetGoApple

private enum DirectKeychain {
    static let service = "org.netgo.direct.device.rust.v1"
    static func query(_ name: String) throws -> [String: Any] {
        guard ["identity", "devices"].contains(name) else {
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
        var status = name == "identity" ? errSecItemNotFound : SecItemUpdate(query as CFDictionary, attributes as CFDictionary)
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
        var created: OpaquePointer?
        if ng_direct_device_create(&options, &created) == 0 { policy = created }
        else { error = "设备身份或授权存储不可用，直连已禁用。请解锁并检查钥匙串；身份不会自动重置。" }
    }
    func destination(_ invitation: String) -> String? {
        guard identity != nil, !invitation.utf8.contains(0), invitation.utf8.count < Int(NG_DIRECT_INVITATION_SIZE) else { return nil }
        var text = [CChar](repeating: 0, count: 46)
        let result = text.withUnsafeMutableBufferPointer { ng_direct_invitation_address(identity, invitation, $0.baseAddress, $0.count) }
        return result == 0 ? String(cString: text) : nil
    }
    deinit { ng_direct_device_destroy(policy) }
}
