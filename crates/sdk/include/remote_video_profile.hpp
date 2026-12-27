#pragma once
#include <algorithm>
#include <array>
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
inline constexpr std::array<std::string_view, 5> qualityNames{"", "low", "balanced", "detail", "fast"};
inline constexpr unsigned qualityIndex(std::string_view name) {
    for (unsigned i = 1; i < qualityNames.size(); ++i)
        if (qualityNames[i] == name) return i;
    return 0;
}
inline const VideoProfile defaultProfile = [] {
    auto value = std::getenv("NETGO_REMOTE_QUALITY");
    return profile(value ? value : "");
}();
inline VideoProfile selectedProfile(unsigned choice) {
    return choice > 0 && choice < qualityNames.size() ? profile(qualityNames[choice]) : defaultProfile;
}

}
