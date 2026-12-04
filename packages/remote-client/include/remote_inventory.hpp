#pragma once
#include <nlohmann/json.hpp>
#include <string>
#include <stdexcept>
#include <algorithm>
#include <unordered_map>
#include "remote_status.hpp"

namespace netgo::remote {
inline bool connectableHost(const nlohmann::json& host) {
    return !host.is_null() && host.value("status", "") == "ready" &&
           (host.value("available_capabilities", 0u) & 1u) && host.value("connect_error", "").empty();
}
inline bool inventoryID(const std::string& value) {
    return !value.empty() && value.size() <= 128 && std::all_of(value.begin(), value.end(), [](unsigned char c) {
        return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_' || c == '-';
    });
}
// Exactly one HTTP/IPC request per UI action. Connection setup uses an indexed
// host lookup, so finding a selected host never walks the inventory again.
template<class Call>
nlohmann::json inventoryPage(Call&& call, const std::string& after = {}, const std::string& host = {}) {
    if ((!after.empty() && !inventoryID(after)) || (!host.empty() && (!after.empty() || !inventoryID(host))))
        throw std::runtime_error("remote_invalid_page");
    const auto path = std::string("/netgo/v2/remote") + (!host.empty() ? "?host_id=" + host : !after.empty() ? "?after=" + after : "");
    auto value = call(path);
    const auto next = value.value("next_after", std::string());
    if (!value.at("hosts").is_array() || value.at("hosts").size() > (host.empty() ? 50 : 1) ||
        (!next.empty() && (!host.empty() || !inventoryID(next) || next <= after)))
        throw std::runtime_error("remote_invalid_page");
    return value;
}

// Refresh replaces only after success; additional pages retain selection data
// and update duplicate IDs if the server inventory changed between requests.
inline void mergeInventoryHosts(nlohmann::json& hosts, const nlohmann::json& page, bool append) {
    if (!append) hosts = nlohmann::json::array();
    std::unordered_map<std::string, size_t> positions;
    for (size_t i = 0; i < hosts.size(); ++i) positions.emplace(hosts[i].at("id").get<std::string>(), i);
    for (const auto& host : page.at("hosts")) {
        const auto id = host.at("id").get<std::string>();
        if (!(host.value("available_capabilities", 0u) & 1u)) {
            auto old = positions.find(id);
            if (old != positions.end()) hosts[old->second] = nullptr;
            continue;
        }
        auto [position, inserted] = positions.emplace(id, hosts.size());
        if (inserted) hosts.push_back(host);
        else hosts[position->second] = host;
    }
    hosts.erase(std::remove_if(hosts.begin(), hosts.end(), [](const auto& host) { return host.is_null(); }), hosts.end());
}
}
