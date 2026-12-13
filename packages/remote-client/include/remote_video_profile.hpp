#pragma once
#include <algorithm>
#include <cstdint>
#include <cstdlib>
#include <string_view>

namespace netgo::remote {
struct VideoProfile {
    unsigned fps, divisor;
    constexpr unsigned bitrate(unsigned width, unsigned height) const {
        return static_cast<unsigned>(std::clamp<std::uint64_t>(
            std::uint64_t(width) * height * fps / divisor, 800000, 6000000));
    }
};
constexpr VideoProfile profile(std::string_view name) {
    if (name == "low") return {15, 10};
    if (name == "detail") return {30, 6};
    if (name == "fast") return {60, 9};
    return {30, 9};
}
inline const VideoProfile desktop_profile = [] {
    auto value = std::getenv("NETGO_REMOTE_QUALITY");
    return profile(value ? value : "");
}();
inline const unsigned desktop_fps = desktop_profile.fps;
inline unsigned desktop_bitrate(unsigned width, unsigned height) {
    return desktop_profile.bitrate(width, height);
}

// Raw capture only. Never discard encoded references to lower the rate.
// Repeated missed deadlines indicate a busy capture/encode/send pipeline.
class CapturePacing {
    unsigned limit_, rate_, idle_ = 0, late_ = 0, healthy_ = 0;
public:
    explicit CapturePacing(unsigned limit = desktop_fps) : limit_(limit), rate_(limit) {}
    unsigned intervalMs() const { return idle_ >= 6 ? 100 : 1000 / rate_; }
    unsigned bitrate(unsigned initial) const { return std::max(800000u, initial * rate_ / limit_); }
    bool observe(bool changed, unsigned delayMs) {
        if (!changed) { idle_ = std::min(idle_ + 1, 6u); return false; }
        idle_ = 0;
        const auto previous = rate_;
        if (delayMs > intervalMs()) {
            healthy_ = 0;
            if (++late_ >= 4) { rate_ = std::max(10u, rate_ * 2 / 3); late_ = 0; }
        } else {
            late_ = 0;
            if (++healthy_ >= 3 * rate_) { rate_ = std::min(limit_, rate_ + 5); healthy_ = 0; }
        }
        return rate_ != previous;
    }
};
}
