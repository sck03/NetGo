#include "remote_capture_pacing.hpp"
#include "test_check.hpp"
using namespace netgo::remote;
using namespace std::chrono_literals;

int main() {
    static_assert(profile("").bitrate(640, 360) == 800000);
    static_assert(profile("balanced").bitrate(1280, 720) == 3072000);
    static_assert(profile("detail").bitrate(1280, 720) == 4608000);
    static_assert(profile("low").fps == 15 && profile("fast").fps == 60);
    static_assert(profile("fast").bitrate(1280, 720) == 6000000);
    static_assert(qualityIndex("unknown") == 0 && qualityIndex("") == 0);
    for (auto choice : {0u, 5u, ~0u}) {
        CHECK(selectedProfile(choice).fps == defaultProfile.fps);
        CHECK(selectedProfile(choice).divisor == defaultProfile.divisor);
    }
    for (unsigned i = 1; i < qualityNames.size(); ++i) {
        CHECK(qualityIndex(qualityNames[i]) == i);
        CHECK(selectedProfile(i).fps == profile(qualityNames[i]).fps);
        CHECK(selectedProfile(i).divisor == profile(qualityNames[i]).divisor);
    }
    const std::chrono::steady_clock::time_point start{1s};
    for (auto fps : {15u, 30u, 60u}) {
        CapturePacing pacing(fps);
        pacing.start(start);
        unsigned count = 0;
        for (auto now = start; now < start + 10s; now += 8ms) {
            if (!pacing.due(now)) continue;
            ++count;
            CHECK(!pacing.observe(now, true));
            CHECK(!pacing.due(now));
        }
        CHECK(count == 10 * fps);
    }
    CapturePacing pacing(30);
    pacing.start(start);
    pacing.observe(start, false);
    CHECK(!pacing.due(start + 4ms) && pacing.due(start + 5ms));
    pacing.observe(start + 8ms, true);
    CHECK(!pacing.due(start + 33ms) && pacing.due(start + 34ms));
    auto now = start;
    for (int i = 0; i < 6; ++i) {
        now += 34ms;
        CHECK(pacing.due(now));
        pacing.observe(now, false);
        CHECK(pacing.due(now + 5ms));
        pacing.observe(now + 5ms, false);
        CHECK(!pacing.due(now + 10ms));
    }
    now += 5ms;
    CHECK(!pacing.due(now + 99ms) && pacing.due(now + 100ms));
    now += 100ms;
    pacing.observe(now, false);
    CHECK(!pacing.due(now + 99ms));
    now += 200ms;
    pacing.observe(now, true);
    CHECK(!pacing.due(now + 33ms) && pacing.due(now + 34ms));
    for (int i = 0; i < 4; ++i) {
        now += 80ms;
        CHECK(pacing.observe(now, true) == (i == 3));
        CHECK(!pacing.due(now + 1ms));
    }
    CHECK(!pacing.due(now + 49ms) && pacing.due(now + 50ms));
    CHECK(pacing.bitrate(3000000) == 2000000);
    for (int i = 0; i < 135; ++i) {
        now += i < 60 ? 50ms : 40ms;
        CHECK(pacing.due(now));
        pacing.observe(now, true);
    }
    CHECK(pacing.bitrate(3000000) == 3000000);
    pacing.start(now + 250ms);
    CHECK(!pacing.due(now + 249ms) && pacing.due(now + 250ms));

    // A late retry reflects compositor timing. It must not count as a slow encoder.
    CapturePacing fast(60);
    fast.start(start);
    now = start;
    for (int i = 0; i < 5; ++i) {
        CHECK(fast.due(now));
        fast.observe(now, false);
        now += 20ms;
        CHECK(fast.due(now));
        CHECK(!fast.observe(now, true));
        now += 17ms;
    }
    for (int i = 0; i < 4; ++i) {
        now += 40ms;
        fast.observe(now, true);
    }
    CHECK(fast.bitrate(6000000) == 4000000);
    fast.start(now);
    CHECK(fast.bitrate(6000000) == 6000000);
}
