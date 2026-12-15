#pragma once
#include <atomic>
#include <thread>
#include <utility>

namespace netgo::desktop {
// The window owns this lane until it handles the completion message. A stop
// request cannot race a new host or change the viewer's cancellation state.
class SharingWorker {
    std::atomic_bool active_{false};
    std::thread thread_;
public:
    bool pending() const { return thread_.joinable(); } // UI thread only
    bool active() const { return active_.load(); }
    void cancel() { active_ = false; }
    template<class Task, class Done> bool start(Task task, Done done) {
        if (pending()) return false;
        active_ = true;
        try {
            thread_ = std::thread([this, task = std::move(task), done = std::move(done)] {
                task();
                active_ = false;
                done();
            });
        } catch (...) { active_ = false; throw; }
        return true;
    }
    void join() { if (pending()) thread_.join(); }
    ~SharingWorker() { cancel(); join(); }
};
}
