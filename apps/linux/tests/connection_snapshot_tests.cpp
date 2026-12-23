#include "connection_snapshot.hpp"
#include <cstdlib>
#include <stdexcept>
#include <string_view>

using namespace netgo::desktop_linux;
using Json = nlohmann::json;
void check(bool value) { if (!value) std::abort(); }
int main() {
    uint64_t revision = 3;
    unsigned profiles = 0, restores = 0;
    std::string restoredSite;
    bool offline = false;
    ControlRequest request = [&](const char *method, const char *path) -> Json {
        const std::string_view route(path);
        if (route == "/desktop/status") return {{"state", "disconnected"}, {"profiles_revision", revision}};
        if (route == "/desktop/unattended") return {{"site", "site"}};
        const std::string_view restorePrefix = "/desktop/unattended/restore?site=";
        if (route.starts_with(restorePrefix)) {
            check(std::string_view(method) == "POST");
            restoredSite = route.substr(restorePrefix.size());
            ++restores;
            return Json::object();
        }
        if (route == "/desktop/profiles") {
            ++profiles;
            if (offline) throw std::runtime_error("read failed");
            return Json::array({{{"ID", "site"}, {"Name", "Updated"}}});
        }
        std::abort();
    };
    auto first = readConnectionSnapshot(request, true, false, "", {}, [] { return true; });
    check(first.profiles.has_value() && first.profilesRevision == 3 && restores == 1 && restoredSite == "site");
    readConnectionSnapshot(request, false, true, "", 3, [] { return true; });
    check(restores == 1); // An empty selected site must never adopt the saved site.
    auto unchanged = readConnectionSnapshot(request, false, false, "site", 3, [] { return true; });
    check(!unchanged.profiles && profiles == 1);
    ++revision;
    auto updated = readConnectionSnapshot(request, false, false, "site", 3, [] { return true; });
    check(updated.profiles.has_value() && updated.profilesRevision == 4);
    // Restarted services may reset the revision; equality, not ordering, matters.
    revision = 0;
    auto restarted = readConnectionSnapshot(request, false, true, "site", 4, [] { return false; });
    check(restarted.profiles.has_value() && restores == 1);
    readConnectionSnapshot(request, false, true, "other-site", 0, [] { return true; });
    check(restores == 2 && restoredSite == "other-site");
    offline = true;
    bool failed = false;
    try { readConnectionSnapshot(request, false, false, "site", 4, [] { return true; }); }
    catch (const std::exception &) { failed = true; }
    check(failed);
    offline = false;
    check(readConnectionSnapshot(request, false, false, "site", 4, [] { return true; }).profiles.has_value());
    check(first.resources.empty());
    Json status = {{"state", "connected"}, {"control_candidate", "home"},
                   {"lease", {{"resources", Json::array({{{"name", "NAS"}, {"cidr", "192.168.1.1/32"}}})}}},
                   {"data", {{"path", "auxiliary_relay"}, {"rx", 2048}, {"total_tx", 3072}}}};
    auto summary = [&] {
        return readConnectionSnapshot([&](const char *, const char *) { return status; },
                                      false, false, "site", 0, [] { return true; }).resources;
    };
    check(summary() == "NAS · 192.168.1.1/32  控制入口 home · VPS 中继 · 接收 / 发送（KiB） 网关 2 / 0 · 全部节点 0 / 3");
    status.erase("lease");
    status["data"] = nullptr;
    check(summary() == "控制入口 home · 等待连接");
}
