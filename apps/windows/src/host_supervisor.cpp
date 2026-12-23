#include "host_supervisor.hpp"
#include <algorithm>
#include <utility>

namespace netgo {
HostSupervisor::HostSupervisor(std::function<std::string()> desired, Run run)
    : desired_(std::move(desired)), run_(std::move(run)) {
    owner_ = std::thread([this] {
        while (!stopped_) {
            try { reconcile(); }
            catch (const std::exception& error) {
                stopSession(); // A failed policy read is not permission to keep sharing.
                std::lock_guard lock(report_); message_ = error.what();
            }
            std::unique_lock lock(wait_);
            wake_.wait_for(lock, std::chrono::seconds(2), [this] { return stopped_.load(); });
        }
        stopSession();
    });
}
HostSupervisor::~HostSupervisor() { shutdown(); }
void HostSupervisor::shutdown() {
    std::lock_guard shutdown(shutdown_);
    { std::lock_guard lock(wait_); stopped_ = true; active_ = false; }
    wake_.notify_all();
    if (owner_.joinable()) owner_.join();
}
void HostSupervisor::stopLocked() {
    active_ = false;
    if (session_.joinable()) session_.join();
    finished_ = false;
    site_.clear();
    { std::lock_guard report(report_); message_.clear(); }
    retry_ = {};
    backoff_ = 2;
}
void HostSupervisor::stopSession(const std::string& site) {
    std::lock_guard lock(lifecycle_);
    if (site.empty() || site == site_) stopLocked();
}
HostSupervisor::Snapshot HostSupervisor::snapshot() {
    std::lock_guard life(lifecycle_);
    std::lock_guard report(report_);
    return {site_, message_, active_ && !finished_};
}
void HostSupervisor::reconcile() {
    std::lock_guard lock(lifecycle_);
    if (stopped_) return;
    const auto target = desired_();
    if (target != site_) { stopLocked(); site_ = target; }
    if (site_.empty()) return;
    const auto now = std::chrono::steady_clock::now();
    if (session_.joinable()) {
        if (!finished_) return;
        session_.join();
        active_ = false;
        if (now - started_ > std::chrono::minutes(1)) backoff_ = 2;
        retry_ = now + std::chrono::seconds(backoff_);
        backoff_ = std::min(30u, backoff_ * 2);
    }
    if (now < retry_) return;
    active_ = true; finished_ = false; started_ = now;
    session_ = std::thread([this, site = site_] {
        auto report = [this](std::string text) { std::lock_guard lock(report_); message_ = std::move(text); };
        try { run_(site, [this] { return active_ && !stopped_; }, report); }
        catch (const std::exception& error) { report(error.what()); }
        catch (...) { report("remote_host_failed"); }
        finished_ = true;
    });
}
}
