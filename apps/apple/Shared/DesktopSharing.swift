#if os(macOS)
import Foundation
import ServiceManagement

// Keep explicit opt-in separate from the OS login item. An enabled login item
// alone never authorizes sharing, including after a failed unregister.
struct DesktopSharing {
    private(set) var requested = UserDefaults.standard.bool(forKey: "remoteUnattended")
    private(set) var registration = SMAppService.mainApp.status
    var enabled: Bool { requested && registration == .enabled }
    var status: String {
        if requested && registration == .requiresApproval { return "等待系统批准登录项，自动共享暂停" }
        if requested && !enabled { return "登录启动不可用，自动共享暂停" }
        if !requested && registration == .enabled { return "无人值守已关闭，系统登录项仍启用" }
        return enabled ? "登录启动已启用，需已登录的桌面" : "无人值守已关闭"
    }

    mutating func refresh() { registration = SMAppService.mainApp.status }

    mutating func setEnabled(_ value: Bool) throws {
        let service = SMAppService.mainApp
        defer { refresh() }
        if value {
            if service.status != .enabled && service.status != .requiresApproval { try service.register() }
            guard service.status == .enabled || service.status == .requiresApproval else { return }
        }
        requested = value
        UserDefaults.standard.set(value, forKey: "remoteUnattended")
        if !value && !DirectStartup.requested && (service.status == .enabled || service.status == .requiresApproval) { try service.unregister() }
    }
}

enum HostEvent {
    case message(String)
    case permissionRequired, listening, stopped, trustedChanged
}
#endif
