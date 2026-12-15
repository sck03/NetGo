#pragma once
#include "remote_video_profile.hpp"
#include <chrono>

namespace netgo::remote {
// Schedule raw capture only. Encoded references are always delivered in order.
class CapturePacing {
    using Time = std::chrono::steady_clock::time_point;
    unsigned limit_, rate_, idle_ = 0, late_ = 0, healthy_ = 0;
    Time deadline_{}, retry_{};

    auto period() const { return std::chrono::nanoseconds(1'000'000'000 / rate_); }

public:
    explicit CapturePacing(unsigned limit = defaultProfile.fps) : limit_(limit), rate_(limit) {}
    unsigned bitrate(unsigned initial) const { return std::max(800000u, initial * rate_ / limit_); }
    bool due(Time now) const { return now >= std::max(deadline_, retry_); }
    void start(Time now) {
        rate_ = limit_;
        deadline_ = now;
        retry_ = {};
        idle_ = late_ = healthy_ = 0;
    }

    // now is the poll start, before acquiring a surface. Allow one short retry
    // per active slot when the compositor hasn't presented yet.
    bool observe(Time now, bool changed) {
        using namespace std::chrono_literals;
        if (!changed && idle_ < 6 && retry_ == Time{} && now + 5ms < deadline_ + period()) {
            retry_ = now + 5ms;
            return false;
        }
        const bool retried = retry_ != Time{};
        retry_ = {};
        const auto previous = rate_;
        const bool missed = now - deadline_ >= period();
        if (!changed) {
            idle_ = std::min(idle_ + 1, 6u);
            late_ = healthy_ = 0;
        } else if (missed && !retried && idle_ < 6) {
            healthy_ = 0;
            if (++late_ >= 4) { rate_ = std::max(10u, rate_ * 2 / 3); late_ = 0; }
        } else {
            late_ = 0;
            if (++healthy_ >= 3 * rate_) { rate_ = std::min(limit_, rate_ + 5); healthy_ = 0; }
        }
        // Keep sub-frame jitter out of the next deadline. Rebase after a
        // stall or an idle interval instead of catching up in a burst.
        if (missed || idle_ >= 6 || rate_ != previous) deadline_ = now;
        if (changed) idle_ = 0;
        deadline_ += idle_ >= 6 ? 100ms : period();
        return rate_ != previous;
    }
};
} // namespace netgo::remote
