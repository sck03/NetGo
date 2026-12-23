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
    if (callbacks.direct ? (!site.empty() || callbacks.bindAddress.empty() || unattended) : site.empty()) return false;
    if (running_.exchange(true)) return false;
    if (worker_.joinable()) worker_.join();
    active_ = true;
    try {
        worker_ = std::thread([this, site = std::move(site), socket = std::move(socket),
                               root = std::move(root), unattended, callbacks = std::move(callbacks)] {
            run(site, socket, root, unattended, callbacks);
            const bool stopped = !active_.exchange(false);
            running_ = false;
            if (stopped) callbacks.status("本机共享已停止");
            else if (callbacks.finished) callbacks.finished();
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
