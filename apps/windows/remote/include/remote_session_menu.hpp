#pragma once
#include "common.hpp"
#include <vector>

namespace netgo::desktop {
enum class SessionAction : UINT {
    none, sendText, receiveText, upload, refreshFiles, cancelTransfer, toggleInput, toggleSound,
    showAccess, download
};
struct SessionChoice {
    SessionAction action{SessionAction::none};
    std::string name;
};
SessionChoice sessionMenu(HWND owner, HWND anchor, bool options, bool direct, uint32_t caps,
                          bool inputPaused, bool audioMuted, const std::vector<std::string> &files);
std::string chooseFile(HWND owner, bool save, const std::string &name = {});
} // namespace netgo::desktop
