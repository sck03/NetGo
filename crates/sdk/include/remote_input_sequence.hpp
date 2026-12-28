#pragma once
#include "netgo_remote_host.h"
#include <chrono>
#include <utility>
#include <vector>

namespace netgo::remote {
// Preflight once, then inject a bounded slice without borrowing the caller's
// authorization callback. Used by platforms that simulate text with key events.
template<class Key> class InputSequence {
    std::vector<std::pair<Key, bool>> keys_;
    std::size_t next_ = 0;
public:
    bool pending() const { return next_ < keys_.size(); }
    void clear() { keys_.clear(); next_ = 0; }
    void assign(std::vector<std::pair<Key, bool>> keys) { keys_ = std::move(keys); next_ = 0; }
    template<class Emit, class Active>
    int step(Emit emit, Active active) {
        // This local slice yields to the media loop. Rust checks the session
        // deadline and authorization through active() before every key.
        using Clock = std::chrono::steady_clock;
        const auto end = Clock::now() + std::chrono::milliseconds(8);
        while (pending()) {
            if (!active()) { clear(); return NG_REMOTE_INPUT_INTERRUPTED; }
            const auto [key, down] = keys_[next_++];
            emit(key, down);
            if (pending() && Clock::now() >= end) return NG_REMOTE_INPUT_PENDING;
        }
        clear();
        return NG_REMOTE_INPUT_APPLIED;
    }
};
}
