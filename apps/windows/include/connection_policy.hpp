#pragma once
#include <algorithm>
#include <chrono>
#include "protocol_text.hpp"
#include <string>
#include <utility>

namespace netgo {
// Startup is a one-shot intent. Never rebuild it from live password, account,
// replace-session or Internet controls after an asynchronous status reply.
class StartupLogin {
    std::string site_, alias_;
public:
    void arm(std::string site) { site_ = std::move(site); alias_.clear(); }
    void cancel() { site_.clear(); alias_.clear(); }
    bool credentials(const std::string& site, std::string alias) {
        if (site_.empty() || !alias_.empty()) return false;
        if (site_ != site || alias.empty()) { cancel(); return false; }
        alias_ = std::move(alias);
        return true;
    }
    std::string take(const std::string& site, const std::string& configuredSite) {
        if (alias_.empty()) return {};
        auto alias = site == site_ && site == configuredSite ? std::move(alias_) : std::string{};
        cancel();
        return alias;
    }
};

inline bool sameRecoveryAccount(const std::string& requested, const std::string& saved) {
    return !requested.empty() && requested == saved;
}
inline bool remoteActiveState(const std::string& state) {
    return state == "connected" || state == "negotiating" || state == "recovering";
}

// A partial login/up/routes sequence must be retried even if status says Connected.
class EngineRestore {
    bool pending_ = false;
public:
    void require() { pending_ = true; }
    template<class Apply> void retry(Apply apply) {
        if (!pending_) return;
        apply();
        pending_ = false;
    }
};
inline std::chrono::system_clock::time_point nextAuthRefresh(
    std::chrono::system_clock::time_point now,
    std::chrono::system_clock::time_point previous,
    std::chrono::system_clock::time_point expires) {
    const auto lead = std::chrono::seconds(expires <= previous ? 30 : 120);
    return std::min(expires, std::max(now + std::chrono::seconds(30), expires - lead));
}

inline bool remoteAllowed(std::string_view method, std::string_view path) {
    constexpr std::string_view base = "/netgo/v2/remote", sessions = "/sessions/";
    if (!path.starts_with(base)) return false;
    path.remove_prefix(base.size());
    if (method == "GET") {
        if (path.empty()) return true;
        for (std::string_view key : {"?after=", "?host_id="})
            if (path.starts_with(key)) return path.size() <= key.size() + 128 && tokenChars(path.substr(key.size()), "_-");
    }
    if (method == "PUT") return path == "/host";
    if (method == "POST" && (path == "/sessions" || path == "/host/heartbeat")) return true;
    if (!path.starts_with(sessions)) return false;
    path.remove_prefix(sessions.size());
    if (path.size() < 22 || !tokenChars(path.substr(0, 22), "_-")) return false;
    path.remove_prefix(22);
    if (method == "POST") return path == "/consume" || path == "/renew";
    return path.empty() && (method == "GET" || method == "DELETE");
}
}
