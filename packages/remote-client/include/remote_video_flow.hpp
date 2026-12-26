#ifndef NETGO_REMOTE_VIDEO_FLOW_HPP
#define NETGO_REMOTE_VIDEO_FLOW_HPP
#include "netgo_remote_client.h"
#include "remote_h264.hpp"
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
    bool echo(std::uint8_t sequence, std::uint64_t now) {
        if (sequence != sequence_ || rtt_ >= 0 || due(now)) return false;
        rtt_ = static_cast<int>(now - start_);
        return true;
    }
};

inline std::string video_summary(unsigned fps, unsigned kbps, int rtt, unsigned recoveries) {
    return "H.264 · 接收 " + std::to_string(kbps) + " kbps · 送解 " + std::to_string(fps) + " FPS" +
        (rtt < 0 ? std::string() : " · RTT " + std::to_string(rtt) + " ms") +
        " · 恢复 " + std::to_string(recoveries) + " 次";
}

// RETRY is normal while a platform waits for an asynchronous display callback.
// Poll the same packet at a bounded rate. Only sustained pressure needs an IDR.
class VideoFlow {
    std::uint64_t since_{}, nextAttempt_{};
    bool waiting_{};
public:
    bool waiting() const { return waiting_; }
    bool ready(std::uint64_t now) const { return !waiting_ || now >= nextAttempt_; }
    // Always poll the socket once between packets, but don't sleep for an
    // additional 5 ms per frame when a decoder can drain an existing backlog.
    unsigned receiveWait(bool empty, std::uint64_t now) const {
        if (empty) return 20;
        return ready(now) ? 0 : unsigned(nextAttempt_ - now);
    }
    bool stalled(std::uint64_t now) const { return waiting_ && now - since_ >= 100; }
    bool accepted(std::int32_t result, std::uint64_t now) {
        if (result == NG_REMOTE_VIDEO_ACCEPTED) {
            waiting_ = false;
            return true;
        }
        if (result != NG_REMOTE_VIDEO_RETRY) throw std::runtime_error("remote_decoder_failed");
        if (!waiting_) since_ = now;
        waiting_ = true;
        nextAttempt_ = now + 5;
        if (now - since_ >= 2200) throw std::runtime_error("remote_decoder_stalled");
        return false;
    }
};

// The high-water mark requests an IDR, but only actual packet loss breaks the
// reference chain. Keep a contiguous backlog while waiting for a decoder slot.
class VideoInbox {
    std::deque<std::vector<std::uint8_t>> packets_;
    std::size_t bytes_ = 0;
    bool gap_ = false, recoveryFrameQueued_ = false;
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
    bool push(std::vector<std::uint8_t> packet, std::uint64_t now, bool stalled = false) {
        check(now);
        if (packet.empty() || packet.size() > max_bytes)
            throw std::runtime_error("remote_decoder_backpressure");
        const bool full = packets_.size() >= max_packets || packet.size() > max_bytes - bytes_;
        const bool restart = (full || congested() || stalled) && restart_frame(packet);
        if (restart) {
            packets_.clear();
            bytes_ = 0;
            gap_ = false;
            recoveryFrameQueued_ = true;
        } else if (full || gap_) {
            if (!gap_) gapStart_ = now;
            gap_ = true;
            return false;
        }
        const auto size = packet.size();
        packets_.push_back(std::move(packet));
        bytes_ += size;
        return restart;
    }
    bool pop() {
        const bool recovered = recoveryFrameQueued_;
        if (recovered) ++recoveries_;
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
