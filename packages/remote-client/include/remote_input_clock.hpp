#pragma once
#include "remote_input.hpp"
#include <limits>
#include <stdexcept>

namespace netgo::remote {
// The peer's monotonic clock is used only to expire input, never for authority.
// Anchoring on receipt deliberately excludes transit time from the estimate:
// a slow network shortens the remaining budget instead of extending it.
class InputClock {
    std::uint64_t peer_, local_, sequence_ = 0;
public:
    InputClock(std::uint64_t peer, std::uint64_t local) : peer_(peer), local_(local) {}
    void observe(std::uint64_t peer, std::uint64_t local) {
        if (peer < peer_ || local < local_) throw std::runtime_error("remote_input_clock_failed");
        peer_ = peer; local_ = local;
    }
    static std::vector<std::uint8_t> echo(std::uint8_t sequence, std::uint64_t now) {
        std::vector<std::uint8_t> body(9); body[0] = sequence;
        for (unsigned i = 0; i < 8; ++i) body[1 + i] = static_cast<std::uint8_t>(now >> (56 - 8 * i));
        return body;
    }
    static std::uint64_t echoClock(const std::vector<std::uint8_t> &body) {
        if (body.size() != 9) throw std::runtime_error("remote_unexpected_message");
        std::uint64_t now = 0;
        for (unsigned i = 1; i < 9; ++i) now = (now << 8) | body[i];
        return now;
    }
    InputEvent batch(InputEvent events, std::uint64_t now) {
        if (now < local_ || peer_ > std::numeric_limits<std::uint64_t>::max() - input_max_age_ms ||
            now - local_ > std::numeric_limits<std::uint64_t>::max() - peer_ - input_max_age_ms ||
            sequence_ == std::numeric_limits<std::uint64_t>::max())
            throw std::runtime_error("remote_input_clock_failed");
        return {{"sequence", ++sequence_}, {"deadline_ms", peer_ + now - local_ + input_max_age_ms},
                {"events", std::move(events)}};
    }
};
class InputBatchFence {
    std::uint64_t sequence_ = 0;
public:
    InputEvent accept(InputEvent batch, std::uint64_t now) {
        if (!batch.is_object() || batch.size() != 3 || !batch.contains("sequence") ||
            !batch["sequence"].is_number_unsigned() || !batch.contains("deadline_ms") ||
            !batch["deadline_ms"].is_number_unsigned() || !batch.contains("events") ||
            !valid_input_batch(batch["events"])) throw std::runtime_error("remote_invalid_input");
        const auto sequence = batch["sequence"].get<std::uint64_t>();
        const auto deadline = batch["deadline_ms"].get<std::uint64_t>();
        if (sequence <= sequence_ || (deadline > now && deadline - now > input_max_age_ms))
            throw std::runtime_error("remote_invalid_input");
        sequence_ = sequence;
        return batch;
    }
};
}
