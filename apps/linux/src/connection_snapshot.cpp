#include "connection_snapshot.hpp"
#include <exception>

namespace netgo::desktop_linux {
namespace {
std::string resourceSummary(const nlohmann::json &status) {
    std::string text;
    if (auto lease = status.find("lease"); lease != status.end()) {
        if (auto resources = lease->find("resources"); resources != lease->end()) {
            for (const auto &item : *resources)
                text += item.value("name", "") + " · " + item.value("cidr", "") + "  ";
        }
    }
    if (status.value("state", "") != "connected") return text;
    const auto entrance = status.value("control_candidate", "");
    if (!entrance.empty()) text += "控制入口 " + entrance + " · ";
    const auto data = status.find("data");
    if (data == status.end() || !data->is_object()) return text + "等待连接";
    const auto path = data->value("path", "");
    text += path == "direct" ? "直连" : path == "local_relay" ? "本地中继" :
            path == "auxiliary_relay" ? "VPS 中继" : path == "relay_unknown" ? "中继（待识别）" : "等待连接";
    auto kib = [&](const char *key) { return std::to_string(data->value(key, uint64_t(0)) / 1024); };
    return text + " · 接收 / 发送（KiB） 网关 " + kib("rx") + " / " + kib("tx") +
           " · 全部节点 " + kib("total_rx") + " / " + kib("total_tx");
}
}

ConnectionSnapshot readConnectionSnapshot(const ControlRequest &request, bool initial, bool restore,
    const std::string &expectedSite, std::optional<uint64_t> knownProfiles,
    const std::function<bool()> &current) {
    ConnectionSnapshot result;
    if (initial) result.settings = request("GET", "/desktop/unattended");
    result.status = request("GET", "/desktop/status");
    const auto phase = result.status.value("state", "");
    const auto restoreSite = initial ? result.settings.value("site", "") : expectedSite;
    if ((initial || restore) && !restoreSite.empty() &&
        (phase == "failed" || phase == "disconnected") && current()) {
        try {
            const auto route = "/desktop/unattended/restore?site=" + restoreSite;
            request("POST", route.c_str());
            result.status = request("GET", "/desktop/status");
        } catch (const std::exception &error) {
            result.restoreError = error.what();
        }
    }
    result.resources = resourceSummary(result.status);
    result.profilesRevision = result.status.value("profiles_revision", uint64_t(0));
    if (!knownProfiles || *knownProfiles != result.profilesRevision)
        result.profiles = request("GET", "/desktop/profiles");
    return result;
}
}
