#pragma once
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstdint>
#include <functional>
#include <mutex>
#include <string>
#include <thread>

namespace netgo {
// Lifecycle only: identity, policy, capture and UI stay behind callbacks.
class HostSupervisor {
public:
    using Active = std::function<bool()>;
    using Report = std::function<void(std::string)>;
    struct Target {
        std::string site, owner;
        std::uint64_t generation = 0;
        bool operator==(const Target&) const = default;
    };
    struct Policy {
        Target target;
        bool ready = false;
    };
    using Run = std::function<void(const Target&, Active, Report)>;
    struct Snapshot { std::string site, message; bool running; };
    HostSupervisor(std::function<Policy()> desired, Run run);
    ~HostSupervisor();
    HostSupervisor(const HostSupervisor&) = delete;
    HostSupervisor& operator=(const HostSupervisor&) = delete;
    void stopSession(const std::string& site = {});
    void shutdown();
    Snapshot snapshot();
private:
    std::function<Policy()> desired_;
    Run run_;
    std::mutex lifecycle_, report_, wait_, shutdown_;
    std::condition_variable wake_;
    std::atomic_bool stopped_ = false, active_ = false, finished_ = false;
    std::thread owner_, session_;
    Target target_;
    std::string message_;
    unsigned backoff_ = 2;
    std::chrono::steady_clock::time_point retry_{}, started_{};
    void stopLocked();
    void reconcile();
};
}
