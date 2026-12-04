#pragma once
#include <algorithm>
#include <cstdint>

namespace netgo::remote {
// Shared initial desktop quality. Network adaptation requires measured feedback;
// a small desktop should not consume the same bitrate as a full-HD display.
inline constexpr unsigned desktop_fps = 20;
inline constexpr unsigned desktop_bitrate(unsigned width, unsigned height) {
    return static_cast<unsigned>(std::clamp<std::uint64_t>(
        std::uint64_t(width) * height * desktop_fps / 6, 800000, 6000000));
}
}
