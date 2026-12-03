#ifndef NETGO_REMOTE_VIDEO_FLOW_HPP
#define NETGO_REMOTE_VIDEO_FLOW_HPP
#include "netgo_remote_client.h"
#include <cstdint>
#include <stdexcept>
#include <deque>
#include <vector>
#include <utility>

namespace netgo::remote {
// One packet is retained by the caller. Keep policy separate from platform
// decoding; retry never acknowledges or skips a compressed reference frame.
class VideoFlow {
    std::uint64_t since_{};
    bool waiting_{};
public:
    bool accepted(std::int32_t result, std::uint64_t now) {
        if (result == NG_REMOTE_VIDEO_ACCEPTED) { waiting_ = false; return true; }
        if (result != NG_REMOTE_VIDEO_RETRY) throw std::runtime_error("remote_decoder_failed");
        if (!waiting_) { since_ = now; waiting_ = true; }
        if (now - since_ >= 750) throw std::runtime_error("remote_decoder_stalled");
        return false;
    }
};

// Decode retry must not stop reading control/audio responses from the transport.
// Retain compressed reference frames in order; overflow closes instead of dropping
// a reference frame or growing memory indefinitely.
class VideoInbox {
    std::deque<std::vector<std::uint8_t>> packets_;
    std::size_t bytes_ = 0;
public:
    static constexpr std::size_t max_packets = 16, max_bytes = 8 * 1024 * 1024;
    bool empty() const { return packets_.empty(); }
    const std::vector<std::uint8_t>& front() const { return packets_.front(); }
    void push(std::vector<std::uint8_t> packet) {
        if (packet.empty() || packets_.size() >= max_packets || packet.size() > max_bytes - bytes_)
            throw std::runtime_error("remote_decoder_backpressure");
        const auto size = packet.size();
        packets_.push_back(std::move(packet));
        bytes_ += size;
    }
    void pop() { bytes_ -= packets_.front().size(); packets_.pop_front(); }
};
}
#endif
