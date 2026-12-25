#pragma once
#include "direct_device.hpp"
#include <functional>
#include <optional>

namespace netgo::desktop {
std::wstring accessSummary(uint32_t caps);
std::wstring deviceNumber(const std::string &code);
bool validControllerCode(const std::string &code, const std::string &local);
uint32_t choosePermissions(HWND owner, uint32_t selected, uint32_t available);
struct GrantRequest { std::string peer; uint32_t caps; unsigned days; };
std::optional<GrantRequest> chooseGrant(HWND owner, const std::string &local, const DirectGrants &grants);
std::optional<GrantRequest> chooseIncoming(HWND owner, const std::string &peer, uint32_t offered,
                                           const std::function<bool()> &running);
enum class GrantAction { cancel, add, revoke, toggleResume };
struct GrantChoice { GrantAction action{GrantAction::cancel}; std::string peer; };
GrantChoice directGrantDialog(HWND owner, const DirectGrants &grants, const std::string &saved,
                              const std::string &address, bool sharing);
} // namespace netgo::desktop
