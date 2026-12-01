#include "netgo_remote_clock.hpp"
#ifdef _WIN32
#include <windows.h>
#elif defined(__APPLE__)
#include <mach/mach_time.h>
#else
#include <time.h>
#endif

namespace netgo::remote {
std::uint64_t monotonic_time_ms() noexcept {
#ifdef _WIN32
    return GetTickCount64();
#elif defined(__APPLE__)
    static const auto scale = []() {
        mach_timebase_info_data_t value{};
        mach_timebase_info(&value);
        return value;
    }();
    if (!scale.denom || !scale.numer) return UINT64_MAX;
    auto ticks = mach_continuous_time(), whole = ticks / scale.denom;
    if (whole > UINT64_MAX / scale.numer) return UINT64_MAX;
    auto nanos = whole * scale.numer, part = (ticks % scale.denom) * scale.numer / scale.denom;
    if (part > UINT64_MAX - nanos) return UINT64_MAX;
    return (nanos + part) / 1000000;
#else
    timespec now{};
    if (clock_gettime(CLOCK_BOOTTIME, &now) != 0 || now.tv_sec < 0) return UINT64_MAX;
    return std::uint64_t(now.tv_sec) * 1000 + std::uint64_t(now.tv_nsec) / 1000000;
#endif
}
}
