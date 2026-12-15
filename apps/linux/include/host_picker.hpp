#pragma once
#include "remote_inventory.hpp"
#include <optional>

namespace netgo::desktop_linux {
// The GTK selection is read when the reply arrives. A removed selection must
// not silently turn into a different desktop just because its row shifted.
class HostPicker {
    nlohmann::json hosts = nlohmann::json::array();
    std::string cursor;
public:
    const std::string &after() const { return cursor; }
    bool empty() const { return hosts.empty(); }
    std::string target(size_t index) const {
        return index < hosts.size() && remote::connectableHost(hosts[index])
            ? hosts[index].at("id").get<std::string>() : std::string();
    }
    std::optional<size_t> merge(const nlohmann::json &page, bool more, size_t selected) {
        const auto previous = selected < hosts.size() ? hosts[selected].at("id").get<std::string>() : std::string();
        const bool initial = hosts.empty();
        remote::mergeInventoryHosts(hosts, page, more);
        cursor = page.value("next_after", "");
        if (initial && !empty()) return 0;
        for (size_t i = 0; i < hosts.size(); ++i)
            if (hosts[i].at("id") == previous) return i;
        return std::nullopt;
    }
    template<class Append> void labels(Append append) const {
        for (const auto &host : hosts) append(remote::hostLabel(host));
    }
};
}
