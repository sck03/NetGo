#pragma once
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <optional>

namespace netgo::desktop_linux {
struct PointerPosition { uint32_t x, y; };
inline std::optional<PointerPosition> framePoint(uint32_t w, uint32_t h, int vw, int vh,
                                                 double x, double y, bool clamp) {
    if (!w || !h || vw <= 0 || vh <= 0 || !std::isfinite(x) || !std::isfinite(y)) return std::nullopt;
    const double scale = std::min(double(vw) / w, double(vh) / h);
    const double left = (vw - w * scale) / 2, top = (vh - h * scale) / 2;
    if (!clamp && (x < left || y < top || x >= left + w * scale || y >= top + h * scale)) return std::nullopt;
    return PointerPosition{uint32_t(std::clamp((x - left) / (w * scale), 0.0, 1.0) * 65535),
                           uint32_t(std::clamp((y - top) / (h * scale), 0.0, 1.0) * 65535)};
}
}
