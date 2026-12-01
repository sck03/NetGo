#pragma once
#include <algorithm>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <functional>
#include <mutex>
#include <optional>
#include <utility>

namespace netgo::remote {
// A queued OS operation owns its inputs and result. The authorization callback
// is borrowed only until wait returns; late UI work can never use that context.
template<class T> class PlatformRequest {
    inline static std::atomic_size_t pending_{0};
    std::mutex mutex_;
    std::condition_variable wake_;
    std::function<bool()> active_;
    bool stopped_ = false;
    bool reserved_ = false;
    std::optional<T> result_;
public:
    explicit PlatformRequest(std::function<bool()> active) : active_(std::move(active)) {
        auto count = pending_.load();
        while (count < 16) {
            if (pending_.compare_exchange_weak(count, count + 1)) { reserved_ = true; break; }
        }
    }
    ~PlatformRequest() { if (reserved_) pending_.fetch_sub(1); }
    bool available() const { return reserved_; }
    bool begin() {
        std::lock_guard lock(mutex_);
        return reserved_ && !stopped_ && active_ && active_();
    }
    void finish(T result) {
        std::lock_guard lock(mutex_);
        if (!stopped_) result_ = std::move(result);
        wake_.notify_one();
    }
    std::optional<T> wait(std::chrono::milliseconds budget) {
        const auto deadline = std::chrono::steady_clock::now() + budget;
        std::unique_lock lock(mutex_);
        while (reserved_ && !result_ && active_ && active_() && std::chrono::steady_clock::now() < deadline)
            wake_.wait_until(lock, std::min(deadline, std::chrono::steady_clock::now() + std::chrono::milliseconds(20)));
        const bool allowed = reserved_ && active_ && active_();
        stopped_ = true;
        active_ = {};
        return allowed ? std::move(result_) : std::nullopt;
    }
};
}
