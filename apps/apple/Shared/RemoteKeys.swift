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

    var shortcuts: [(title: String, codes: [Int])] {
        let modifier = self == .mac ? 91 : 162
        let prefix = self == .mac ? "⌘" : "Ctrl+"
        let editing = [("全选 · \(prefix)A", [modifier, 65]), ("复制 · \(prefix)C", [modifier, 67]),
                       ("粘贴 · \(prefix)V", [modifier, 86]), ("撤销 · \(prefix)Z", [modifier, 90])]
        let system: [(String, [Int])]
        switch self {
        case .windows:
            system = [("显示桌面 · Win+D", [91, 68]), ("窗口视图 · Win+Tab", [91, 9]),
                      ("切换窗口 · Alt+Tab", [164, 9]), ("关闭窗口 · Alt+F4", [164, 115]),
                      ("任务管理器 · Ctrl+Shift+Esc", [162, 160, 27]),
                      ("恢复标签页 · Ctrl+Shift+T", [162, 160, 84]), ("全屏 · F11", [122])]
        case .mac:
            system = [("显示桌面 · ⌘F3", [91, 114]), ("窗口总览 · Ctrl+↑", [162, 38]),
                      ("切换应用 · ⌘Tab", [91, 9]), ("关闭窗口 · ⌘W", [91, 87]),
                      ("强制退出面板 · ⌥⌘Esc", [164, 91, 27]),
                      ("恢复标签页 · ⇧⌘T", [160, 91, 84]), ("全屏 · Ctrl+⌘F", [162, 91, 70])]
        case .linux:
            system = [("显示桌面 · Super+D", [91, 68]), ("窗口视图 · Super", [91]),
                      ("切换窗口 · Alt+Tab", [164, 9]), ("关闭窗口 · Alt+F4", [164, 115]),
                      ("恢复标签页 · Ctrl+Shift+T", [162, 160, 84]), ("全屏 · F11", [122])]
        }
        return editing + system + RemoteKeys.navigation
    }
}

// The wire protocol uses virtual key codes; platform scan codes stay here.
enum RemoteKeys {
    static let navigation: [(title: String, codes: [Int])] = [
        ("退格", [8]), ("回车", [13]), ("Esc", [27]), ("Tab", [9]),
        ("删除", [46]),
        ("左", [37]), ("上", [38]), ("右", [39]), ("下", [40])
    ]
    static func chord(_ codes: [Int]) -> [[String: Any]] {
        codes.map { event($0, down: true) } + codes.reversed().map { event($0, down: false) }
    }
    static func event(_ code: Int,down: Bool, keypadEnter: Bool = false) -> [String:Any] {
        ["type":"key","code":code,"down":down,"extended":keypadEnter || [33,34,35,36,37,38,39,40,45,46,91,92,93,111,144,163,165].contains(code)]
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
    let pointer = trackpad ? "单指移动指针，轻点单击，长按后拖动。" : "轻点定位并单击，滑动拖动。"
    return pointer + "右键请点底部工具条的“右键”。原始比例下双指滚动，" + viewport
}
