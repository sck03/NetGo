#ifndef NETGO_REMOTE_VIDEO_FLOW_HPP
#define NETGO_REMOTE_VIDEO_FLOW_HPP
#include "netgo_remote_client.h"
#include <cstdint>
#include <stdexcept>
#include <deque>
#include <vector>
#include <utility>
#include <string>

namespace netgo::remote {
// Sample decoder acceptance independently of the platform's display refresh.
// One probe per interval, echoed only by the host. Never use wall clocks or
// let an old echo masquerade as the current round trip.
class VideoStats {
    std::uint64_t start_, bytes_ = 0, frames_ = 0;
    int rtt_ = -1;
    std::uint8_t sequence_ = 0;
public:
    explicit VideoStats(std::uint64_t now) : start_(now) {}
    void received(std::size_t size) { bytes_ += size; }
    void accepted() { ++frames_; }
    bool due(std::uint64_t now) const { return now - start_ >= 2000; }
    std::uint64_t fps(std::uint64_t now) const { return frames_ * 1000 / (now - start_); }
    std::uint64_t kbps(std::uint64_t now) const { return bytes_ * 8 / (now - start_); }
    int rtt() const { return rtt_; }
    std::uint8_t restart(std::uint64_t now) {
        start_ = now; frames_ = bytes_ = 0; rtt_ = -1;
        return ++sequence_;
    }
    void echo(std::uint8_t sequence, std::uint64_t now) {
        if (sequence == sequence_ && rtt_ < 0 && !due(now)) rtt_ = static_cast<int>(now - start_);
    }
};

inline std::string video_summary(unsigned fps, unsigned kbps, int rtt, unsigned recoveries) {
    return "H.264 · 接收 " + std::to_string(kbps) + " kbps · 送解 " + std::to_string(fps) + " FPS" +
        (rtt < 0 ? std::string() : " · RTT " + std::to_string(rtt) + " ms") +
        " · 恢复 " + std::to_string(recoveries) + " 次";
}

// One packet is retained by the caller. Keep policy separate from platform
// decoding; retry never acknowledges or skips a compressed reference frame.
class VideoFlow {
    std::uint64_t since_{};
    bool waiting_{};
public:
    bool waiting() const { return waiting_; }
    bool accepted(std::int32_t result, std::uint64_t now) {
        if (result == NG_REMOTE_VIDEO_ACCEPTED) { waiting_ = false; return true; }
        if (result != NG_REMOTE_VIDEO_RETRY) throw std::runtime_error("remote_decoder_failed");
        if (!waiting_) { since_ = now; waiting_ = true; }
        if (now - since_ >= 2200) throw std::runtime_error("remote_decoder_stalled");
        return false;
    }
};

// Only restart at a self-contained Annex B access unit. A bare I slice,
// a length-prefixed stream or a packet without parameter sets is not enough.
inline bool restart_frame(const std::vector<std::uint8_t>& frame) {
    bool sps = false, pps = false;
    for (std::size_t i = 2; i + 2 < frame.size(); ++i) {
        if (frame[i] != 1 || frame[i-1] || frame[i-2]) continue;
        const auto type = frame[i+1] & 31;
        if (type == 7) sps = true;
        if (type == 8 && sps) pps = true;
        if (type >= 1 && type <= 5) return type == 5 && sps && pps;
    }
    return false;
}

// Keep the retry packet alive until the decoder accepts it or a complete
// restart frame arrives. Never submit a dependent slice across a gap.
class VideoInbox {
    std::deque<std::vector<std::uint8_t>> packets_;
    std::size_t bytes_ = 0;
    bool gap_ = false;
    std::uint64_t gapStart_ = 0;
    unsigned recoveries_ = 0;
public:
    static constexpr std::size_t max_packets = 16, max_bytes = 8 * 1024 * 1024;
    bool empty() const { return packets_.empty(); }
    const std::vector<std::uint8_t>& front() const { return packets_.front(); }
    bool congested() const { return gap_ || packets_.size() >= 4; }
    unsigned recoveries() const { return recoveries_; }
    void check(std::uint64_t now) const {
        if (gap_ && now - gapStart_ >= 2000) throw std::runtime_error("remote_decoder_backpressure");
    }
    void push(std::vector<std::uint8_t> packet, std::uint64_t now) {
        check(now);
        if (packet.empty() || packet.size() > max_bytes)
            throw std::runtime_error("remote_decoder_backpressure");
        const bool full = packets_.size() >= max_packets || packet.size() > max_bytes - bytes_;
        if ((full || congested()) && restart_frame(packet)) {
            packets_.clear(); bytes_ = 0; gap_ = false; ++recoveries_;
        } else if (full || gap_) {
            if (!gap_) { gapStart_ = now; gap_ = true; }
            return;
        }
        const auto size = packet.size();
        packets_.push_back(std::move(packet));
        bytes_ += size;
    }
    void pop() { bytes_ -= packets_.front().size(); packets_.pop_front(); }
};
}
#endif
