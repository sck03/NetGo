#pragma once
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <memory>
#include <mutex>
#include <thread>
#include <utility>

namespace netgo::remote {
// Tasks must own all their state and may not capture UI objects or borrowed
// references. A stalled kernel IO retains just that state, with a global cap.
class OwnedWorker {
    struct Completion {
        std::mutex mutex;
        std::condition_variable wake;
        bool done = false;
    };
    inline static std::atomic_uint active_{0};
    static constexpr unsigned limit = 16;
    std::shared_ptr<Completion> completion_;
    std::thread thread_;
public:
    bool started() const { return thread_.joinable(); }
    template<class Task> bool start(Task task) {
        if (started()) return true;
        auto count = active_.load();
        do { if (count >= limit) return false; } while (!active_.compare_exchange_weak(count, count + 1));
        try {
            completion_ = std::make_shared<Completion>();
            thread_ = std::thread([done = completion_, task = std::move(task)]() mutable {
                try { task(); } catch (...) {}
                { std::lock_guard lock(done->mutex); done->done = true; }
                --active_;
                done->wake.notify_all();
            });
        } catch (...) { --active_; throw; }
        return true;
    }
    bool finish(std::chrono::milliseconds timeout) noexcept {
        if (!started()) return true;
        std::unique_lock lock(completion_->mutex);
        if (!completion_->wake.wait_for(lock, timeout, [&] { return completion_->done; })) return false;
        lock.unlock();
        thread_.join();
        return true;
    }
    ~OwnedWorker() {
        // Only the shared, resource-owning task survives. Its completion drops
        // the capacity reservation even after its media/session owner has gone.
        if (thread_.joinable()) thread_.detach();
    }
};
}
