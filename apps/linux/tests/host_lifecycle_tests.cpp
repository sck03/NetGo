#include "host_session.hpp"
#include <chrono>
#include <future>
#include <stdexcept>

using namespace netgo::desktop_linux;
// Replace only the platform media loop: exercise the real thread ownership,
// rejected start, cancellation, restart and destruction on every build host.
void HostSession::run(const std::string&, const std::string&, const std::string&, bool,
                      const Callbacks& callbacks) {
    callbacks.status("entered");
    while (active_) std::this_thread::sleep_for(std::chrono::milliseconds(1));
}
extern "C" void ng_remote_host_cancel(ng_remote_host*) {}

void require(bool value) { if (!value) throw std::runtime_error("host lifecycle regression"); }
int main() {
    HostSession sharing, other;
    std::promise<void> entered;
    auto ready = entered.get_future();
    require(sharing.start("site", "socket", "root", true, {{}, {}, [&](std::string code) {
        if (code == "entered") entered.set_value();
    }, {}}));
    require(ready.wait_for(std::chrono::seconds(2)) == std::future_status::ready);
    require(!sharing.start("site", "socket", "root", false, {}));
    require(other.start("site", "socket", "root", false, {{}, {}, [](std::string) {}, {}}));
    other.stop(); other.join();
    require(!other.running() && sharing.running());
    sharing.stop(); sharing.join();
    require(!sharing.running());
    require(sharing.start("site", "socket", "root", true, {{}, {}, [](std::string) {}, {}}));
    sharing.stop(); sharing.join();
    require(!sharing.running());
    require(!sharing.start("", "socket", "root", true, {}));
}
