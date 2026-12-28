import Foundation
import Security

struct SiteItem: Identifiable, Equatable {
    let id: String
    let name: String
    let raw: String
    let importID: String
    var trusted = false

    static func sameAuthority(_ old: [String: Any], _ next: [String: Any]) -> Bool {
        old["Origin"] as? String == next["Origin"] as? String &&
        old["CA"] as? String == next["CA"] as? String
    }
}

struct SiteLogin {
    let site: SiteItem
    let alias: String
    let password: String
    let internet: Bool
    let replace: Bool
    let remember: Bool
    let restore: Bool

    // Credentials travel only in the transient provider start options.
    var options: [String: NSObject] {
        ["profile": site.raw as NSString, "import_id": site.importID as NSString,
         "trusted": NSNumber(value: site.trusted), "alias": alias as NSString,
         "password": password as NSString, "internet": NSNumber(value: internet),
         "replace": NSNumber(value: replace), "remember": NSNumber(value: remember),
         "restore": NSNumber(value: restore)]
    }

    static func forget(_ id: String) -> Bool {
        guard !id.isEmpty, let group = Bundle.main.object(forInfoDictionaryKey: "NetGoLoginGroup") as? String,
              !group.isEmpty else { return false }
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrAccessGroup as String: group,
            kSecAttrService as String: "org.netgo.ios.rust",
            kSecAttrAccount as String: "login_" + id
        ]
        let result = SecItemDelete(query as CFDictionary)
        return result == errSecSuccess || result == errSecItemNotFound
    }
}
