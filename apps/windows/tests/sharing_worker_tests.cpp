#include "sharing_worker.hpp"
#include <chrono>
#include <future>
#include <stdexcept>
using namespace std::chrono_literals;
void require(bool ok) { if (!ok) throw std::runtime_error("sharing lifetime"); }
int main() {
    netgo::desktop::SharingWorker host, viewer;
    std::promise<void> done;
    auto completion = done.get_future();
    require(host.start([&] { while (host.active()) std::this_thread::sleep_for(1ms); }, [&] { done.set_value(); }));
    require(viewer.start([&] { while (viewer.active()) std::this_thread::sleep_for(1ms); }, [] {}));
    viewer.cancel(); viewer.join();
    require(host.active() && !host.start([] {}, [] {}));
    require(viewer.start([&] { while (viewer.active()) std::this_thread::sleep_for(1ms); }, [] {}));
    host.cancel();
    require(completion.wait_for(2s) == std::future_status::ready && !host.active());
    require(viewer.active() && !host.start([] {}, [] {}));
    host.join();
    require(host.start([] {}, [] {}));
    host.join();
    require(!host.pending() && !host.active());
}
