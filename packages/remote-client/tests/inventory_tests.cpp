#include "remote_inventory.hpp"
#include "remote_video_profile.hpp"
#include "test_check.hpp"
using Json = nlohmann::json;
using namespace netgo::remote;
int main() {
    static_assert(profile("").bitrate(640, 360) == 800000);
    static_assert(profile("balanced").bitrate(1280, 720) == 3072000);
    static_assert(profile("detail").bitrate(1280, 720) == 4608000);
    static_assert(profile("low").fps == 15 && profile("fast").fps == 60);
    static_assert(profile("fast").bitrate(1280, 720) == 6000000);
    CapturePacing pacing(30);
    for (int i=0; i<6; ++i) pacing.observe(false, 0);
    CHECK(pacing.intervalMs() == 100);
    pacing.observe(true, 0);
    CHECK(pacing.intervalMs() == 33);
    for (int i=0; i<4; ++i) pacing.observe(true, 40);
    CHECK(pacing.intervalMs() == 50 && pacing.bitrate(3000000) == 2000000);
    for (int i=0; i<200; ++i) pacing.observe(true, 0);
    CHECK(pacing.intervalMs() == 33 && pacing.bitrate(3000000) == 3000000);
    Json host{{"status", "ready"}, {"available_capabilities", 1}, {"desktop_scope", "user_session"}};
    CHECK(connectableHost(host));
    host["connect_error"] = "remote_access_disabled";
    CHECK(!connectableHost(host));
    CHECK(accessMessage(host.at("connect_error").get<std::string>()) != "remote_access_disabled");
    host["connect_error"] = "";
    host["status"] = "offline";
    CHECK(!connectableHost(host));
    CHECK(!connectableHost(nullptr));
    int calls = 0;
    auto page = inventoryPage([&](const std::string& path) {
        ++calls; CHECK(path == "/netgo/v2/remote");
        return Json{{"hosts", Json::array({{{"id", "a"}, {"available_capabilities", 1}}})}, {"next_after", "a"}};
    });
    CHECK(calls == 1 && page.at("next_after") == "a");
    inventoryPage([&](const std::string& path) {
        ++calls; CHECK(path == "/netgo/v2/remote?host_id=z");
        return Json{{"hosts", Json::array({{{"id", "z"}}})}};
    }, {}, "z");
    CHECK(calls == 2);
    for (const auto& cursor : {"a", "../admin", "?bad=1"}) {
        bool rejected = false;
        try { inventoryPage([&](const std::string&) { return Json{{"hosts", Json::array()}, {"next_after", cursor}}; }, "a"); }
        catch (...) { rejected = true; }
        CHECK(rejected);
    }
    Json hosts = Json::array();
    mergeInventoryHosts(hosts, page, false);
    mergeInventoryHosts(hosts, {{"hosts", Json::array({{{"id", "a"}, {"available_capabilities", 1}, {"name", "updated"}}, {{"id", "b"}, {"available_capabilities", 1}}})}}, true);
    CHECK(hosts.size() == 2 && hosts[0].at("name") == "updated");
    mergeInventoryHosts(hosts, {{"hosts", Json::array({{{"id", "a"}, {"available_capabilities", 0}}})}}, true);
    CHECK(hosts.size() == 1 && hosts[0].at("id") == "b");
    mergeInventoryHosts(hosts, {{"hosts", Json::array()}}, false);
    CHECK(hosts.empty());
}
