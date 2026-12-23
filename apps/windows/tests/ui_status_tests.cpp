#include "ui.hpp"
#include <cstdlib>

using namespace netgo;
static void check(bool ok) { if (!ok) std::abort(); }

int main() {
    Json status{{"state", "connected"}, {"control", "auxiliary"}, {"control_candidate", "home"},
                {"data", {{"path", "local_relay"}, {"rx", 2048}, {"total_tx", 3072}}},
                {"remote_host", {{"site", "office"}, {"running", false}, {"message", "retry"}}},
                {"lease", {{"resources", Json::array({{{"name", "NAS"}}})}}}};
    auto text = connectionText(status, true);
    check(text.summary.starts_with(L"本地中继"));
    check(text.details.find(L"VPS 备用入口（home）") != std::wstring::npos);
    check(text.details.find(L"2 / 0 KiB") != std::wstring::npos && text.details.find(L"0 / 3 KiB") != std::wstring::npos);
    check(text.details.find(L"等待恢复\r\nretry") != std::wstring::npos);
    check(&connectionResources(status) == &status.at("lease").at("resources"));
    check(text.summary.find(L"局域网") != std::wstring::npos);
    status["internet"] = true;
    check(connectionText(status, true).summary.find(L"互联网出口") != std::wstring::npos);
    status["lease"]["resources"] = Json::array();
    check(connectionText(status, true).summary.find(L"未启用转发资源") != std::wstring::npos);
    auto previous = status;
    status["data"] = nullptr;
    status["remote_host"] = nullptr;
    check(connectionResources(status) == connectionResources(previous));
    status["lease"] = nullptr;
    status["error"] = "lease_expired";
    check(connectionResources(status).empty());
    check(connectionText(status, false).summary == errorText("lease_expired"));
    check(connectionLog(Json::array()) == L"暂无连接记录。");
    auto log = connectionLog(Json::array({{{"state", "failed"}, {"error", "lease_expired"}}}));
    check(log.ends_with(stateText("failed") + L" · " + errorText("lease_expired") + L"\r\n"));
}
