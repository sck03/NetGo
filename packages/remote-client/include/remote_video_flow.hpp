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
    bool waiting_{}, recoveryWindow_{};
public:
    bool waiting() const { return waiting_; }
    void reset() { since_ = 0; waiting_ = recoveryWindow_ = false; }
    // A random-access frame is ready to retry, but it does not make a stuck
    // decoder healthy. Keep the original recovery deadline until decode succeeds.
    void resumeAtKeyframe() { waiting_ = false; }
    bool accepted(std::int32_t result, std::uint64_t now) {
        if (result == NG_REMOTE_VIDEO_ACCEPTED) {
            since_ = 0;
            waiting_ = recoveryWindow_ = false;
            return true;
        }
        if (result != NG_REMOTE_VIDEO_RETRY) throw std::runtime_error("remote_decoder_failed");
        if (!recoveryWindow_) { since_ = now; recoveryWindow_ = true; }
        waiting_ = true;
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

// Retain compressed reference frames within limits. During recovery, discard new
// dependent frames and resume only at a self-contained Annex B access unit.
class VideoInbox {
    std::deque<std::vector<std::uint8_t>> packets_;
    std::size_t bytes_ = 0;
    bool gap_ = false, decoderRecovery_ = false, recoveryFrameQueued_ = false;
    std::uint64_t gapStart_ = 0;
    unsigned recoveries_ = 0;
    void beginGap(std::uint64_t now) {
        if (!gap_) { gapStart_ = now; gap_ = true; }
    }
public:
    static constexpr std::size_t max_packets = 16, max_bytes = 8 * 1024 * 1024;
    bool empty() const { return packets_.empty(); }
    const std::vector<std::uint8_t>& front() const { return packets_.front(); }
    bool recoveryNeeded() const { return decoderRecovery_ || gap_ || packets_.size() >= 4; }
    bool congested() const { return recoveryNeeded(); }
    unsigned recoveries() const { return recoveries_; }
    void beginDecoderRecovery(std::uint64_t now) {
        decoderRecovery_ = true;
        beginGap(now);
    }
    void check(std::uint64_t now) const {
        if (gap_ && now - gapStart_ >= 2000) throw std::runtime_error("remote_decoder_backpressure");
    }
    bool push(std::vector<std::uint8_t> packet, std::uint64_t now) {
        check(now);
        if (packet.empty() || packet.size() > max_bytes)
            throw std::runtime_error("remote_decoder_backpressure");
        const bool full = packets_.size() >= max_packets || packet.size() > max_bytes - bytes_;
        const bool congested = packets_.size() >= 4;
        const bool recover = full || congested || gap_ || decoderRecovery_;
        bool recovered = false;
        if (recover && restart_frame(packet)) {
            packets_.clear(); bytes_ = 0; gap_ = decoderRecovery_ = false; recoveryFrameQueued_ = true; ++recoveries_;
            recovered = true;
        } else if (full || congested || gap_ || decoderRecovery_) {
            beginGap(now);
            return false;
        }
        const auto size = packet.size();
        packets_.push_back(std::move(packet));
        bytes_ += size;
        return recovered;
    }
    bool pop() {
        const bool recovered = recoveryFrameQueued_;
        bytes_ -= packets_.front().size();
        packets_.pop_front();
        recoveryFrameQueued_ = false;
        return recovered;
    }
};

// Send the first request immediately, then coalesce repeats to at most one per
// 750 ms. A successful recovery starts a fresh request window.
class KeyframeRequestPacer {
    bool sent_ = false;
    std::uint64_t last_ = 0;
public:
    bool due(bool needed, std::uint64_t now) {
        if (!needed) return false;
        if (sent_ && now - last_ < 750) return false;
        sent_ = true;
        last_ = now;
        return true;
    }
    void reset() { sent_ = false; last_ = 0; }
};
}
#endif
