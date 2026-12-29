import Foundation
import Security

enum SiteVault {
    // The extension keeps device keys private. Only remembered logins need
    // the access group shared with the app for offline removal.
    private static func query(_ account: String) -> [String: Any]? {
        var item: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: "org.netgo.ios.rust",
            kSecAttrAccount as String: account
        ]
        if account.hasPrefix("login_") {
            guard let group = Bundle.main.object(forInfoDictionaryKey: "NetGoLoginGroup") as? String,
                  !group.isEmpty else { return nil }
            item[kSecAttrAccessGroup as String] = group
        }
        return item
    }

    static func removeLogin(_ id: String) -> Bool {
        guard let item = query("login_" + id) else { return false }
        let status = SecItemDelete(item as CFDictionary)
        return status == errSecSuccess || status == errSecItemNotFound
    }

    static func read(_ account: String) -> Data? {
        guard var item = query(account) else { return nil }
        item[kSecReturnData as String] = true
        var value: CFTypeRef?
        switch SecItemCopyMatching(item as CFDictionary, &value) {
        case errSecSuccess: return value as? Data
        case errSecItemNotFound: return Data()
        default: return nil
        }
    }

    static func write(_ data: Data, to account: String) -> Bool {
        guard var item = query(account) else { return false }
        let values = [kSecValueData as String: data]
        let status = SecItemUpdate(item as CFDictionary, values as CFDictionary)
        if status != errSecItemNotFound { return status == errSecSuccess }
        item[kSecValueData as String] = data
        item[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        return SecItemAdd(item as CFDictionary, nil) == errSecSuccess
    }
}
