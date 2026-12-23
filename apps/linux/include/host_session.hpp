#pragma once
#include "netgo_remote_direct.h"
#include <functional>
#include <string>
#include <atomic>
#include <mutex>
#include <thread>

struct _GtkWindow;

namespace netgo::desktop_linux {
// Owns the host worker independently of the viewer and its input/media state.
// Start/stop come from the UI; callbacks dispatch UI work explicitly.
class HostSession {
public:
    struct Callbacks {
        std::function<_GtkWindow*()> window;
        std::function<void(std::function<void()>)> dispatch;
        std::function<void(std::string)> status;
        std::function<void()> permissionBlocked;
        const ng_direct_identity *direct = nullptr;
        std::string bindAddress{};
        std::function<void()> finished{};
    };
    ~HostSession();
    bool start(std::string site, std::string socket, std::string root, bool unattended, Callbacks callbacks);
    void stop();
    void join(); // Application shutdown only; ordinary UI cancellation is async.
    bool running() const { return running_; }
private:
    void run(const std::string& site, const std::string& socket, const std::string& root,
             bool unattended, const Callbacks& callbacks);
    std::atomic_bool active_{false}, running_{false};
    std::mutex mutex_;
    ng_remote_host* host_ = nullptr;
    std::thread worker_;
};
}
