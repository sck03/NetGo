#include "host_session.hpp"
#include <utility>

namespace netgo::desktop_linux {
HostSession::~HostSession() {
    stop();
    join();
}
void HostSession::join() {
    if (worker_.joinable()) worker_.join();
}

bool HostSession::start(std::string site, std::string socket, std::string root,
                        bool unattended, Callbacks callbacks) {
    if (site.empty() || running_.exchange(true)) return false;
    if (worker_.joinable()) worker_.join();
    active_ = true;
    try {
        worker_ = std::thread([this, site = std::move(site), socket = std::move(socket),
                               root = std::move(root), unattended, callbacks = std::move(callbacks)] {
            run(site, socket, root, unattended, callbacks);
            if (!active_) callbacks.status("本机共享已停止");
            active_ = false;
            running_ = false;
        });
    } catch (...) {
        active_ = false;
        running_ = false;
        throw;
    }
    return true;
}

void HostSession::stop() {
    active_ = false;
    std::lock_guard lock(mutex_);
    if (host_) ng_remote_host_cancel(host_);
}

}
