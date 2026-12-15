#pragma once
#include "common.hpp"
#include <optional>

namespace netgo {
std::wstring errorText(const std::string& error);
std::wstring stateText(const std::string& state);
struct ConnectionText {
    std::wstring details, summary;
};
ConnectionText connectionText(const Json &status, bool selected);
std::wstring connectionLog(const Json &events);
const Json &connectionResources(const Json &status);
std::filesystem::path profileFileDialog(HWND owner, bool save, const wchar_t *title);
std::optional<Json> advancedProfileDialog(HWND owner, HFONT font, const Json &profile, bool create);
std::optional<Json> profileDialog(HWND owner, const Json& profile, bool create);
}
