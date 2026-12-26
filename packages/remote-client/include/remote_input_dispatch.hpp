#pragma once
#include "netgo_remote_host.h"
#include "remote_input.hpp"
#include <functional>
#include <algorithm>
#include <limits>
#include <stdexcept>
#include <utility>

namespace netgo::remote {
// One acknowledged batch in flight. All platform input remains on the media
// thread; continuations own their data but never retain the borrowed probe.
class InputDispatch {
    InputEvent events_, results_;
    std::size_t index_ = 0;
    std::uint64_t deadline_ = 0;
    bool aborted_ = false;
public:
    bool pending() const { return events_.is_array(); }
    void interrupt() { aborted_ = true; }
    void submit(InputEvent events, std::uint64_t deadline = std::numeric_limits<std::uint64_t>::max()) {
        if (pending() || !valid_input_batch(events)) throw std::runtime_error("remote_invalid_input");
        events_ = std::move(events);
        results_ = InputEvent::array();
        index_ = 0;
        deadline_ = std::min(deadline, monotonic_time_ms() + input_apply_ms);
        aborted_ = false;
    }
    template<class Apply, class Allowed>
    InputEvent step(Apply apply, Allowed allowed) {
        if (!pending()) return nullptr;
        auto slice = monotonic_time_ms() + 8;
        do {
            auto& event = events_[index_];
            std::function<bool()> active = [&] { return !aborted_ && allowed() && monotonic_time_ms() < deadline_; };
            auto result = active() ? apply(event, active) : NG_REMOTE_INPUT_INTERRUPTED;
            if (result < 0) throw std::runtime_error("remote_input_unavailable");
            if (result == NG_REMOTE_INPUT_PENDING && active()) return nullptr;
            if (result == NG_REMOTE_INPUT_PENDING) result = NG_REMOTE_INPUT_INTERRUPTED;
            if (result != NG_REMOTE_INPUT_APPLIED && !aborted_) {
                aborted_ = true;
                std::function<bool()> release = [] { return true; };
                if (apply(InputEvent{{"type", "release"}}, release) != NG_REMOTE_INPUT_APPLIED)
                    throw std::runtime_error("remote_input_unavailable");
            }
            if (event["type"] == "text" || result != NG_REMOTE_INPUT_APPLIED) {
                InputEvent report{{"action", "input"}, {"type", event["type"]}, {"done", true}};
                if (event.contains("id")) report["id"] = event["id"];
                if (result != NG_REMOTE_INPUT_APPLIED)
                    report["error"] = result == NG_REMOTE_INPUT_UNSUPPORTED ? "remote_input_unsupported" : "remote_input_interrupted";
                results_.push_back(std::move(report));
            }
            ++index_;
            if (index_ == events_.size()) {
                events_ = nullptr;
                return std::exchange(results_, InputEvent());
            }
        } while (monotonic_time_ms() < slice);
        return nullptr;
    }
};
}
