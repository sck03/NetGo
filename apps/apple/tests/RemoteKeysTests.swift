import Foundation

@main struct RemoteKeysTests {
    static func main() {
        let chord = RemoteKeys.chord([17, 65])
        precondition(chord.compactMap { $0["code"] as? Int } == [17, 65, 65, 17])
        precondition(chord.compactMap { $0["down"] as? Bool } == [true, true, false, false])
        precondition(chord.allSatisfy { $0["extended"] as? Bool == false })

        for (_, codes) in RemoteKeys.shortcuts {
            let events = RemoteKeys.chord(codes)
            precondition(!codes.isEmpty && events.count == codes.count * 2)
            precondition(events.prefix(codes.count).allSatisfy { $0["down"] as? Bool == true })
            precondition(events.suffix(codes.count).allSatisfy { $0["down"] as? Bool == false })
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
