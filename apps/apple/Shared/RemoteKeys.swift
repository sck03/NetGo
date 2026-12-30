import Foundation

// The wire protocol uses virtual key codes; platform scan codes stay here.
enum RemoteKeys {
    static let shortcuts: [(title: String, codes: [Int])] = [
        ("退格", [8]), ("回车", [13]), ("Esc", [27]), ("Tab", [9]),
        ("删除", [46]), ("全选", [17, 65]), ("复制", [17, 67]), ("粘贴", [17, 86]),
        ("切换窗口 (Alt+Tab)", [18, 9]), ("系统键", [91]),
        ("显示桌面 (Win+D)", [91, 68]), ("窗口视图 (Win+Tab)", [91, 9]),
        ("关闭窗口 (Alt+F4)", [18, 115]), ("任务管理器 (Ctrl+Shift+Esc)", [17, 16, 27]),
        ("全屏 (F11)", [122]),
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
