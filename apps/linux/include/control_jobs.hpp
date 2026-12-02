#pragma once
#include <condition_variable>
#include <functional>
#include <mutex>
#include <thread>
#include <utility>

namespace netgo::desktop_linux {
// One service worker, one foreground reservation. A command may replace a
// queued poll or follow a running poll. Additional timer ticks are coalesced.
class ControlJobs {
public:
    using Work = std::function<void()>;
    ControlJobs() : worker_([this] { run(); }) {}
    ~ControlJobs() { stop(); }

    template<class Prepare> bool command(Prepare prepare) {
        std::lock_guard lock(mutex_);
        if (stopped_ || command_) return false;
        pending_ = prepare(); // Called on the submitting thread only after admission.
        command_ = true;
        ready_.notify_one();
        return true;
    }
    void poll(Work work) {
        std::lock_guard lock(mutex_);
        if (stopped_ || running_ || pending_) return;
        pending_ = std::move(work);
        ready_.notify_one();
    }
    bool idle() {
        std::lock_guard lock(mutex_);
        return !running_ && !pending_;
    }
    void stop() {
        {
            std::lock_guard lock(mutex_);
            stopped_ = true;
            pending_ = {};
        }
        ready_.notify_one();
        if (worker_.joinable()) worker_.join();
    }
private:
    void run() {
        std::unique_lock lock(mutex_);
        for (;;) {
            ready_.wait(lock, [this] { return stopped_ || pending_; });
            if (stopped_) return;
            Work work = std::exchange(pending_, {});
            const bool isCommand = command_;
            running_ = true;
            lock.unlock();
            work();
            lock.lock();
            running_ = false;
            if (isCommand) command_ = false;
        }
    }
    std::mutex mutex_;
    std::condition_variable ready_;
    Work pending_;
    bool stopped_ = false, running_ = false, command_ = false;
    std::thread worker_;
};
}
