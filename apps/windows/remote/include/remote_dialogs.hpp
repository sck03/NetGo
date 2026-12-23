#pragma once
#include "direct_device.hpp"

namespace netgo::desktop {
std::wstring accessSummary(uint32_t caps);
enum class GrantAction { cancel, revoke, toggleResume };
uint32_t choosePermissions(HWND owner, HWND button, uint32_t selected, uint32_t available);
struct GrantChoice { GrantAction action{GrantAction::cancel}; std::string peer; };
GrantChoice directGrantDialog(HWND owner, const DirectGrants &grants, const std::string &saved, const std::string &address);
} // namespace netgo::desktop
