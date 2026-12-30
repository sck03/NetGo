import Foundation

enum RemotePlatform: String, CaseIterable {
    case windows = "Windows", mac = "macOS", linux = "Linux"

    init(name: String) {
        switch name.lowercased() {
        case "mac", "macos", "darwin": self = .mac
        case "linux": self = .linux
        default: self = .windows
        }
    }

    func supports(_ code: Int) -> Bool {
        self != .mac || !KeyContract.macUnsupportedKeys.contains(code)
    }

    var quickActions: [KeyContract.Shortcut] {
        switch self {
        case .windows: KeyContract.windowsQuick
        case .mac: KeyContract.macQuick
        case .linux: KeyContract.linuxQuick
        }
    }

    var shortcuts: [KeyContract.Shortcut] {
        let editing = self == .mac ? KeyContract.sharedMacEditing : KeyContract.sharedEditing
        let system: [KeyContract.Shortcut]
        switch self {
        case .windows: system = KeyContract.windowsSystem
        case .mac: system = KeyContract.macSystem
        case .linux: system = KeyContract.linuxSystem
        }
        return editing + quickActions + system + KeyContract.sharedSystem
    }
}

// The wire protocol uses virtual key codes; platform scan codes stay here.
enum RemoteKeys {
    static let navigation = KeyContract.sharedNavigation
    static func chord(_ codes: [Int]) -> [[String: Any]] {
        codes.map { event($0, down: true) } + codes.reversed().map { event($0, down: false) }
    }
    static func event(_ code: Int,down: Bool, keypadEnter: Bool = false) -> [String:Any] {
        ["type": "key", "code": code, "down": down, "extended": keypadEnter || KeyContract.extendedKeys.contains(code)]
    }
    static func hid(_ code: Int) -> Int? {
        if (4...29).contains(code) { return code-4+65 }
        if (30...38).contains(code) { return code-30+49 }
        if (58...69).contains(code) { return code-58+112 }
        if (104...115).contains(code) { return code-104+124 }
        if (89...97).contains(code) { return code-89+97 }
        return [39:48,40:13,41:27,42:8,43:9,44:32,45:189,46:187,47:219,48:221,49:220,
                51:186,52:222,53:192,54:188,55:190,56:191,57:20,73:45,74:36,75:33,76:46,
                77:35,78:34,79:39,80:37,81:40,82:38,224:162,225:160,226:164,227:91,
                83:144,84:111,85:106,86:109,87:107,88:13,98:96,99:110,101:93,
                228:163,229:161,230:165,231:92][code]
    }
}

func remoteGestureHelp(trackpad: Bool, input: Bool) -> String {
    let viewport = "捏合缩放，放大后双指平移。"
    guard input else { return viewport }
    let pointer = trackpad ? "单指移动指针，轻点单击，长按后拖动。点“右键”在当前指针位置单击。"
        : "轻点定位并单击，滑动拖动。先选“右键”，再轻点画面指定位置。"
    return pointer + "原始比例下双指滚动，" + viewport
}
