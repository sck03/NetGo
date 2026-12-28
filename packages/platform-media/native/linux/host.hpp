#pragma once
#include "client.hpp"
#include "netgo_media.h"
#include <filesystem>
#include <stdexcept>
namespace netgo::desktop_linux {
struct UnsupportedInput : std::runtime_error {
    UnsupportedInput() : std::runtime_error("remote_key_unavailable") {}
};
class HostPlatform {
  public:
    HostPlatform(uint32_t quality, uint64_t display);
    ~HostPlatform();
    HostPlatform(const HostPlatform &) = delete;
    uint32_t prepare(uint32_t capabilities, const std::filesystem::path &restorePath, bool persistent,
                     std::function<bool()> active);
    void open(uint32_t capabilities, uint32_t &width, uint32_t &height, uint32_t &fps);
    bool poll(uint8_t *output, size_t capacity, size_t &length);
    void requestKeyframe() noexcept;
    int32_t input(const Json &, const std::function<bool()> &active);
    void close() noexcept;

  private:
    struct Impl;
    std::unique_ptr<Impl> impl_;
};
} // namespace netgo::desktop_linux
