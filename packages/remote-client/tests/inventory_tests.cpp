#include "remote_inventory.hpp"
#include "test_check.hpp"
#include <fstream>
using Json = nlohmann::json;
using namespace netgo::remote;
int main() {
    std::ifstream messages("remote-status.json");
    CHECK(messages.good());
    const auto catalog = Json::parse(messages);
    CHECK(catalog.is_object() && !catalog.empty());
    for (const auto& [code, text] : catalog.items()) CHECK(accessMessage(code) == text.get<std::string>());
    CHECK(accessMessage("future_code") == "future_code");
    auto contract = inventoryPage([](const std::string& path) {
        CHECK(path == "/netgo/v2/remote?after=a");
        std::ifstream input("remote-inventory.json");
        CHECK(input.good());
        return Json::parse(input);
    }, "a");
    Json items;
    mergeInventoryHosts(items, contract, false);
    CHECK(contract.at("next_after") == "e" && items.size() == 3);
    CHECK(items[0].at("id") == "b" && connectableHost(items[0]) && hostLabel(items[0]).find("需本机确认") != std::string::npos);
    CHECK(items[1].at("id") == "c" && !connectableHost(items[1]) && hostLabel(items[1]).find("授权免确认") != std::string::npos);
    CHECK(items[2].at("id") == "d" && !connectableHost(items[2]) && hostLabel(items[2]).find("已达上限") != std::string::npos);
    Json host{{"status", "ready"}, {"available_capabilities", 1}, {"desktop_scope", "user_session"}};
    CHECK(connectableHost(host));
    CHECK(hostLabel(host).find("确认方式未知") != std::string::npos);
    host["require_consent"] = false;
    CHECK(hostLabel(host).find("授权免确认") != std::string::npos);
    host["require_consent"] = true;
    CHECK(hostLabel(host).find("需本机确认") != std::string::npos);
    host["require_consent"] = 0;
    CHECK(hostLabel(host).find("确认方式未知") != std::string::npos);
    host["connect_error"] = "remote_access_disabled";
    CHECK(!connectableHost(host));
    CHECK(std::string(connectionError(host)) == "remote_access_disabled");
    CHECK(std::string(connectionError(items[2])) == "remote_session_limit");
    host["connect_error"] = "unrecognized";
    CHECK(!connectableHost(host));
    CHECK(accessMessage(host.at("connect_error").get<std::string>()) != "remote_access_disabled");
    host["connect_error"] = "";
    host["status"] = "offline";
    CHECK(!connectableHost(host));
    CHECK(!connectableHost(nullptr));
    int calls = 0;
    auto page = inventoryPage([&](const std::string& path) {
        ++calls; CHECK(path == "/netgo/v2/remote");
        return Json{{"hosts", Json::array({{{"id", "a"}, {"capabilities", 1}, {"available_capabilities", 3}}})}, {"next_after", "a"}};
    });
    CHECK(calls == 1 && page.at("next_after") == "a");
    CHECK(page.at("hosts")[0].at("available_capabilities") == 1);
    CHECK(hostLabel(page.at("hosts")[0]).find("a · 状态未知") == 0 && !connectableHost(page.at("hosts")[0]));
    inventoryPage([&](const std::string& path) {
        ++calls; CHECK(path == "/netgo/v2/remote?host_id=z");
        return Json{{"hosts", Json::array({{{"id", "z"}, {"capabilities", 1}, {"available_capabilities", 1}}})}};
    }, {}, "z");
    CHECK(calls == 2);
    auto invalid = [&](Json response) {
        try { inventoryPage([&](const std::string&) { return response; }); }
        catch (const std::runtime_error &e) { return std::string(e.what()) == "remote_invalid_page"; }
        return false;
    };
    auto broken = page;
    CHECK(invalid(nullptr) && invalid(Json::object()));
    broken["next_after"] = nullptr;
    CHECK(invalid(broken));
    broken.erase("next_after");
    CHECK(invalid(broken));
    for (const auto &value : Json::array({true, -1, 4294967296ULL, 1.25, "1"})) {
        broken = page;
        broken["hosts"][0]["available_capabilities"] = value;
        CHECK(invalid(broken));
        broken = page;
        broken["hosts"][0]["capabilities"] = value;
        CHECK(invalid(broken));
    }
    for (const auto* field : {"id", "status", "name", "desktop_scope", "connect_error"}) {
        broken = page;
        broken["hosts"][0][field] = nullptr;
        CHECK(invalid(broken));
    }
    broken = page;
    while (broken["hosts"].size() < 51) broken["hosts"].push_back(page["hosts"][0]);
    CHECK(invalid(broken));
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
