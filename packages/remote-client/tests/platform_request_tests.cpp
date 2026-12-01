#include "remote_platform_request.hpp"
#include "test_check.hpp"
#include <atomic>
#include <memory>
#include <string>
#include <thread>
#include <vector>

int main() {
    using netgo::remote::PlatformRequest;
    using namespace std::chrono_literals;
    std::atomic_bool live = true;
    int checks = 0;
    auto queued = std::make_shared<PlatformRequest<std::string>>([&] { ++checks; return live.load(); });
    live = false;
    CHECK(!queued->wait(100ms));
    const auto before = checks;
    CHECK(!queued->begin());
    queued->finish("late");
    CHECK(checks == before); // No borrowed authorization is called after return.

    auto slow = std::make_shared<PlatformRequest<std::string>>([] { return true; });
    CHECK(slow->begin());
    CHECK(!slow->wait(10ms));
    slow->finish("late OS result");
    CHECK(!slow->begin());

    PlatformRequest<std::string> ready([] { return true; });
    std::thread worker([&] { if (ready.begin()) ready.finish("ready"); });
    const auto result = ready.wait(1s);
    worker.join();
    CHECK(result && *result == "ready");
    {
        std::vector<std::unique_ptr<PlatformRequest<std::string>>> blocked;
        for (int i = 0; i < 32; ++i) {
            auto next = std::make_unique<PlatformRequest<std::string>>([] { return true; });
            if (next->available()) blocked.push_back(std::move(next));
        }
        CHECK(!blocked.empty() && blocked.size() <= 16);
        PlatformRequest<std::string> overflow([] { return true; });
        CHECK(!overflow.available() && !overflow.begin());
    }
    PlatformRequest<std::string> recovered([] { return true; });
    CHECK(recovered.available());
}
