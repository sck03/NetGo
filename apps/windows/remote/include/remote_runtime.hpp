#pragma once
#include "common.hpp"
#include "netgo_remote_direct.h"
#include "media_runtime.hpp"
#include <functional>
#include <optional>

namespace netgo::desktop {
struct Frame {
    unsigned width{}, height{};
    std::vector<unsigned char> bgra;
};
struct Callbacks {
    std::function<bool()> running;
    std::function<void(std::string)> status;
    std::function<void(std::shared_ptr<const Frame>)> present;
    std::function<bool(const std::string &, uint32_t)> consent;
    std::function<std::vector<Json>()> inputs;
    std::function<void(uint32_t)> permissions;
    bool unattended = false;
    const ng_direct_identity *direct = nullptr; // owned by window until both workers join
    std::string bindAddress;
    std::function<std::vector<Json>()> commands;
    std::function<void(Json)> event;
    std::function<bool()> displayActive;
    // The agent uses its in-process controller; window processes use IPC.
    std::function<Json(const Json &, const std::function<bool()>&)> control;
};
std::string clipboardText(const std::optional<std::string> &value = std::nullopt);
void host(video::MediaRuntime &media, const std::string &site, Callbacks callbacks);
void view(video::MediaRuntime &media, const std::string &site, const std::string &host, uint32_t capabilities, Callbacks callbacks);
Json inventory(const std::string &site, const std::string &after, const std::function<bool()> &active = {});
} // namespace netgo::desktop
