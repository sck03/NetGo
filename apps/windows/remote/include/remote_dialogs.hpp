#pragma once
#include "common.hpp"

namespace netgo::desktop {
std::wstring accessSummary(uint32_t caps);
enum class GrantAction { cancel, revoke, toggleResume };
GrantAction directGrantDialog(HWND owner, const std::string &peer, uint32_t caps,
                              const std::string &saved, const std::string &address);
} // namespace netgo::desktop
