// The OS can stop the provider before a final status reply reaches the app.
enum SystemTunnelPhase: Equatable {
    case offline, starting, online, recovering, stopping

    var acceptsStatus: Bool { self == .online || self == .recovering }
    var message: String {
        switch self {
        case .offline: return "未连接"
        case .starting: return "连接中…"
        case .online: return "已连接"
        case .recovering: return "正在恢复连接"
        case .stopping: return "正在断开"
        }
    }
}
