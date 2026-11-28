#pragma once
#include <cstdint>

namespace netgo::remote {
inline constexpr unsigned command_rate_limit = 256;
inline constexpr unsigned command_burst = 4;
inline constexpr uint64_t command_interval_ms = 20;

// Keep bursts below the host limit even when media makes receive() return
// immediately. No sleeps here: input, media, renewal and cancellation keep running.
class CommandPacer {
    uint64_t next_ = 0;
public:
    bool ready(uint64_t now) {
        if (now < next_) return false;
        next_ = now + command_interval_ms;
        return true;
    }
};
}
