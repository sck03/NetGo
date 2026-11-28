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
    bool offline = false;
    ControlRequest request = [&](const char *method, const char *path) -> Json {
        const std::string_view route(path);
        if (route == "/desktop/status") return {{"state", "disconnected"}, {"profiles_revision", revision}};
        if (route == "/desktop/unattended") return {{"site", "site"}};
        if (route == "/desktop/unattended/restore") { check(std::string_view(method) == "POST"); ++restores; return Json::object(); }
        if (route == "/desktop/profiles") {
            ++profiles;
            if (offline) throw std::runtime_error("read failed");
            return Json::array({{{"ID", "site"}, {"Name", "Updated"}}});
        }
        std::abort();
    };
    auto first = readConnectionSnapshot(request, true, false, {}, [] { return true; });
    check(first.profiles.has_value() && first.profilesRevision == 3 && restores == 1);
    auto unchanged = readConnectionSnapshot(request, false, false, 3, [] { return true; });
    check(!unchanged.profiles && profiles == 1);
    ++revision;
    auto updated = readConnectionSnapshot(request, false, false, 3, [] { return true; });
    check(updated.profiles.has_value() && updated.profilesRevision == 4);
    // Restarted services may reset the revision; equality, not ordering, matters.
    revision = 0;
    auto restarted = readConnectionSnapshot(request, false, true, 4, [] { return false; });
    check(restarted.profiles.has_value() && restores == 1);
    offline = true;
    bool failed = false;
    try { readConnectionSnapshot(request, false, false, 4, [] { return true; }); }
    catch (const std::exception &) { failed = true; }
    check(failed);
    offline = false;
    check(readConnectionSnapshot(request, false, false, 4, [] { return true; }).profiles.has_value());
}
