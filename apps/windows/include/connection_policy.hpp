#pragma once
#include <algorithm>
#include <chrono>
#include <regex>
#include <string>

namespace netgo {
inline bool remoteActiveState(const std::string& state) {
    return state == "connected" || state == "negotiating" || state == "recovering";
}
inline std::chrono::system_clock::time_point nextAuthRefresh(
    std::chrono::system_clock::time_point now,
    std::chrono::system_clock::time_point previous,
    std::chrono::system_clock::time_point expires) {
    const auto lead = std::chrono::seconds(expires <= previous ? 30 : 120);
    return std::min(expires, std::max(now + std::chrono::seconds(30), expires - lead));
}

inline bool remoteAllowed(const std::string& method, const std::string& path) {
    static const std::regex inventory(R"(^/netgo/v2/remote(\?(after|host_id)=[A-Za-z0-9_-]{1,128})?$)");
    static const std::regex session(R"(^/netgo/v2/remote/sessions/[A-Za-z0-9_-]{22}$)");
    static const std::regex action(R"(^/netgo/v2/remote/sessions/[A-Za-z0-9_-]{22}/(consume|renew)$)");
    return (method == "GET" && std::regex_match(path, inventory)) ||
        (method == "PUT" && path == "/netgo/v2/remote/host") ||
        (method == "POST" && (path == "/netgo/v2/remote/host/heartbeat" || path == "/netgo/v2/remote/sessions" || std::regex_match(path, action))) ||
        ((method == "GET" || method == "DELETE") && std::regex_match(path, session));
}
}
