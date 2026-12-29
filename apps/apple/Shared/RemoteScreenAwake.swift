import UIKit

// UIApplication's idle timer is shared by every scene. A disappearing window
// must not undo another visible viewer's keep-awake request.
@MainActor enum RemoteScreenAwake {
    private static var owners = Set<UUID>()
    private static var previous = false

    static func set(_ owner: UUID, enabled: Bool) {
        if enabled {
            if owners.isEmpty { previous = UIApplication.shared.isIdleTimerDisabled }
            owners.insert(owner)
            UIApplication.shared.isIdleTimerDisabled = true
        } else if owners.remove(owner) != nil, owners.isEmpty {
            UIApplication.shared.isIdleTimerDisabled = previous
        }
    }
}
