#pragma once
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstdint>
#include <mutex>

namespace netgo::remote {
// A monitor sleeps until its next control request and wakes immediately on teardown.
class PollWait {
    std::atomic_bool stopped_ = false;
    bool pending_ = false;
    std::mutex mutex_;
    std::condition_variable wake_;
public:
    bool stopped() const { return stopped_.load(); }
    void stop() {
        { std::lock_guard lock(mutex_); stopped_ = true; }
        wake_.notify_all();
    }
    // Remember a binding change even if the old request has not returned yet.
    void request() {
        { std::lock_guard lock(mutex_); pending_ = true; }
        wake_.notify_one();
    }
    void pause(std::uint64_t milliseconds) {
        std::unique_lock lock(mutex_);
        wake_.wait_for(lock, std::chrono::milliseconds(milliseconds), [this] { return pending_ || stopped(); });
        pending_ = false;
    }
    void until(std::uint64_t deadline, std::uint64_t now) {
        if (now < deadline) pause(deadline - now);
    }
};
}
