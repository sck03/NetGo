#pragma once
#include <nlohmann/json.hpp>
#include <string>
#include <stdexcept>
#include <algorithm>
#include <unordered_map>
#include "remote_status.hpp"

namespace netgo::remote {
inline std::string hostLabel(const nlohmann::json& host) {
    const auto error = host.value("connect_error", "");
    const auto status = host.value("status", "");
    const auto state = !error.empty() ? accessMessage(error) :
        status == "ready" ? "可连接" : status == "busy" ? "正在使用" :
        status == "offline" ? "主机失联" : status == "vpn_offline" ? "VPN 未连接" :
        status == "disabled" ? "共享已关闭" : "状态未知";
    const auto consent = host.find("require_consent");
    const auto policy = consent == host.end() || !consent->is_boolean() ? "确认方式未知" :
        consent->get<bool>() ? "需本机确认" : "授权免确认";
    const auto name = host.contains("name") ? host.at("name").get<std::string>() : host.value("id", "");
    return name + " · " + state + " · " + policy + " · " + desktopScope(host.value("desktop_scope", ""));
}

inline const char* connectionError(const nlohmann::json& host) {
    if (!host.is_object()) return "remote_host_unavailable";
    const auto error = host.value("connect_error", "");
    if (error == "remote_access_disabled") return "remote_access_disabled";
    if (error == "remote_session_limit") return "remote_session_limit";
    if (!error.empty()) return "remote_host_unavailable";
    const auto status = host.value("status", "");
    if (status == "busy") return "remote_host_busy";
    if (status != "ready") return "remote_host_unavailable";
    return (host.value("available_capabilities", 0u) & 1u) ? nullptr : "remote_view_forbidden";
}
inline bool connectableHost(const nlohmann::json& host) { return !connectionError(host); }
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
    if (!value.is_object() || !value.contains("hosts") || !value.at("hosts").is_array() ||
        (value.contains("next_after") ? !value.at("next_after").is_string() : host.empty()))
        throw std::runtime_error("remote_invalid_page");
    const auto next = value.value("next_after", std::string());
    if (value.at("hosts").size() > (host.empty() ? 50 : 1) ||
        (!next.empty() && (!host.empty() || !inventoryID(next) || next <= after)))
        throw std::runtime_error("remote_invalid_page");
    // Reject malformed rows on the worker, before the UI mutates its last good snapshot.
    for (auto &item : value.at("hosts")) {
        if (!item.contains("id") || !item.at("id").is_string()) throw std::runtime_error("remote_invalid_page");
        const auto id = item.value("id", std::string());
        if (!inventoryID(id) || (!host.empty() && id != host))
            throw std::runtime_error("remote_invalid_page");
        for (auto key : {"available_capabilities", "capabilities"}) {
            const auto caps = item.find(key);
            if (caps == item.end() || !caps->is_number_integer() || caps->template get<uint64_t>() > UINT32_MAX)
                throw std::runtime_error("remote_invalid_page");
        }
        item["available_capabilities"] = item.value("available_capabilities", 0u) & item.value("capabilities", 0u);
        for (auto key : {"name", "status", "desktop_scope", "connect_error"})
            if (auto field = item.find(key); field != item.end() && !field->is_string())
                throw std::runtime_error("remote_invalid_page");
    }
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
