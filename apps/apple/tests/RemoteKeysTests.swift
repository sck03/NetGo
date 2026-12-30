import Foundation

@main struct RemoteKeysTests {
    static func main() {
        let chord = RemoteKeys.chord([17, 65])
        precondition(chord.compactMap { $0["code"] as? Int } == [17, 65, 65, 17])
        precondition(chord.compactMap { $0["down"] as? Bool } == [true, true, false, false])
        precondition(chord.allSatisfy { $0["extended"] as? Bool == false })

        for platform in RemotePlatform.allCases {
            precondition(platform.quickActions.count == 2)
            precondition(platform.quickActions.first?.title.hasPrefix("显示桌面") == true)
            precondition(platform.quickActions.last?.title.hasPrefix("窗口") == true)
            for (_, codes) in platform.shortcuts {
                let events = RemoteKeys.chord(codes)
                precondition(codes.allSatisfy(platform.supports))
                precondition(!codes.isEmpty && events.count == codes.count * 2)
                precondition(events.compactMap { $0["code"] as? Int } == codes + Array(codes.reversed()))
                precondition(events.prefix(codes.count).allSatisfy { $0["down"] as? Bool == true })
                precondition(events.suffix(codes.count).allSatisfy { $0["down"] as? Bool == false })
            }
        }
        for name in ["mac", "macOS", "darwin"] { precondition(RemotePlatform(name: name) == .mac) }
        precondition(RemotePlatform(name: "LINUX") == .linux)
        precondition(RemotePlatform(name: "") == .windows)
        precondition(RemotePlatform(name: "unknown") == .windows)
        func codes(_ platform: RemotePlatform, _ action: String) -> [Int]? {
            platform.shortcuts.first { $0.title.hasPrefix(action) }?.codes
        }
        precondition(codes(.mac, "复制") == [91, 67] && codes(.mac, "粘贴") == [91, 86])
        for platform in [RemotePlatform.windows, .linux] {
            precondition(codes(platform, "复制") == [162, 67] && codes(platform, "粘贴") == [162, 86])
            precondition(codes(platform, "关闭窗口") == [164, 115])
        }
        precondition(codes(.mac, "关闭窗口") == [91, 87])
        precondition(codes(.mac, "切换应用") == [91, 9])
        precondition(codes(.mac, "全屏") == [162, 91, 70])
        precondition(codes(.windows, "任务管理器") == [162, 160, 27])
        for trackpad in [false, true] {
            let help = remoteGestureHelp(trackpad: trackpad, input: false)
            precondition(help.contains("捏合缩放") && help.contains("双指平移"))
            precondition(!help.contains("滚动") && !help.contains("单击"))
        }
        for code in [33, 34, 35, 36, 37, 38, 39, 40, 45, 46, 91, 92, 93, 111, 144, 163, 165] {
            precondition(RemoteKeys.event(code, down: true)["extended"] as? Bool == true)
        }
        precondition(RemoteKeys.event(13, down: true)["extended"] as? Bool == false)
        precondition(RemoteKeys.event(13, down: true, keypadEnter: true)["extended"] as? Bool == true)
        precondition(RemoteKeys.hid(224) == 162 && RemoteKeys.hid(228) == 163)
        precondition(RemoteKeys.hid(89) == 97 && RemoteKeys.hid(98) == 96)
        precondition(RemoteKeys.hid(101) == 93)
        precondition(RemoteKeys.hid(0) == nil)
    }
}
