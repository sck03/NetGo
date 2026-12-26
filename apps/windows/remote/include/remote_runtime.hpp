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
struct HostCallbacks {
    std::function<bool()> running;
    std::function<void(std::string)> status;
    // Zero denies. Direct hosts may grant a subset, sites require the exact ticket.
    std::function<uint32_t(const std::string &, uint32_t, int64_t *)> consent;
    bool unattended = false;
    const ng_direct_identity *direct = nullptr; // owned by window until both workers join
    std::string bindAddress;
    // The agent uses its in-process controller; window processes use IPC.
    std::function<Json(const Json &, const std::function<bool()>&)> control;
};
struct ViewerCallbacks {
    std::function<bool()> running;
    std::function<void(std::string)> status;
    std::function<void(std::shared_ptr<const Frame>)> present;
    std::function<int32_t(char *, size_t, size_t *)> inputs;
    std::function<void(uint32_t)> permissions;
    const ng_direct_identity *direct = nullptr;
    std::function<std::vector<Json>()> commands;
    std::function<void(Json)> event;
    std::function<bool()> displayActive;
    std::function<bool()> muted;
};
std::string clipboardText(const std::optional<std::string> &value = std::nullopt);
void host(video::MediaRuntime &media, const std::string &site, HostCallbacks callbacks);
void view(video::MediaRuntime &media, const std::string &site, const std::string &host, uint32_t capabilities, ViewerCallbacks callbacks);
Json inventory(const std::string &site, const std::string &after, const std::function<bool()> &active = {});
} // namespace netgo::desktop
