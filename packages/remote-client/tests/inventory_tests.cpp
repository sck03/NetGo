#include "remote_inventory.hpp"
#include "test_check.hpp"
using Json = nlohmann::json;
using namespace netgo::remote;
int main() {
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
