#pragma once
#include <cstdint>

namespace netgo::remote {
// Wire convention: +120 is up vertically, right horizontally (Windows wheel units).
inline constexpr unsigned x11_wheel_button(int steps, bool horizontal) {
    return horizontal ? (steps > 0 ? 7u : 6u) : (steps > 0 ? 4u : 5u);
}
inline constexpr double portal_wheel_delta(int delta, bool horizontal) {
    return (horizontal ? delta : -delta) / 120.0;
}
// X11 exposes discrete wheel buttons. Keep sub-step input until it accumulates;
// the two axes and direction changes must not lose precision.
class WheelAccumulator {
    int vertical_ = 0, horizontal_ = 0;
public:
    int consume(int delta, bool horizontal) {
        auto& remainder = horizontal ? horizontal_ : vertical_;
        const auto total = std::int64_t(remainder) + delta;
        remainder = int(total % 120);
        return int(total / 120);
    }
    void reset() { vertical_ = horizontal_ = 0; }
};
}
