#pragma once
#include "netgo_remote_host.h"
#include "netgo_remote_clock.hpp"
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
    template<class Emit, class Active, class Clock>
    int step(Emit emit, Active active, Clock now) {
        const auto end = now() + 8;
        while (pending()) {
            if (!active()) { clear(); return NG_REMOTE_INPUT_INTERRUPTED; }
            const auto [key, down] = keys_[next_++];
            emit(key, down);
            if (pending() && now() >= end) return NG_REMOTE_INPUT_PENDING;
        }
        clear();
        return NG_REMOTE_INPUT_APPLIED;
    }
    template<class Emit, class Active> int step(Emit emit, Active active) {
        return step(emit, active, monotonic_time_ms);
    }
};
}
