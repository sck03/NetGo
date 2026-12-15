#pragma once
#include "client.hpp"
#include <atomic>
#include <filesystem>
#include <stdexcept>
namespace netgo::desktop_linux {
// The UI changes the next capture only. Active encoders keep their negotiated rate.
inline std::atomic_uint nextHostQuality{0};
struct UnsupportedInput : std::runtime_error {
    UnsupportedInput() : std::runtime_error("remote_key_unavailable") {}
};
class HostPlatform {
  public:
    HostPlatform();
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
