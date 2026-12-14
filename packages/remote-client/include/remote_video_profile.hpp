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

}
