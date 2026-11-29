#include "remote_commands.hpp"
#include "test_check.hpp"
#include <future>
using namespace netgo::remote;
using Json = nlohmann::json;
int main() {
    auto entered = std::make_shared<std::promise<void>>();
    auto release = std::make_shared<std::promise<void>>();
    auto cleaned = std::make_shared<std::promise<void>>();
    auto wait = release->get_future().share();
    auto done = cleaned->get_future();
    auto state = std::make_shared<int>(42);
    std::weak_ptr<int> lifetime = state;
    auto worker = std::make_unique<CommandWorker>([state, entered, wait](const Json&, const std::function<bool()>& active) {
        entered->set_value(); wait.wait(); CHECK(*state == 42 && !active());
        return Json{{"done", true}};
    }, [cleaned] { try { cleaned->set_value(); } catch (...) {} });
    state.reset();
    CHECK(worker->submit({{"id", uint64_t(1)}, {"action", "file.list"}}));
    CHECK(entered->get_future().wait_for(std::chrono::seconds(2)) == std::future_status::ready);
    const auto start = std::chrono::steady_clock::now();
    worker.reset();
    CHECK(std::chrono::steady_clock::now() - start < std::chrono::seconds(1));
    CHECK(!lifetime.expired());
    release->set_value();
    CHECK(done.wait_for(std::chrono::seconds(2)) == std::future_status::ready);
    const auto deadline = std::chrono::steady_clock::now() + std::chrono::seconds(2);
    while (!lifetime.expired() && std::chrono::steady_clock::now() < deadline) std::this_thread::yield();
    CHECK(lifetime.expired());

    // Closing a filesystem handle may itself stall. Final resource destruction
    // must stay on the worker, including when its owner requested shutdown.
    struct SlowClose {
        std::shared_future<void> release;
        std::promise<void> closing;
        std::shared_ptr<std::promise<void>> finished;
        ~SlowClose() { closing.set_value(); release.wait(); finished->set_value(); }
    };
    auto closeGate = std::make_shared<std::promise<void>>();
    auto resource = std::make_shared<SlowClose>();
    resource->release = closeGate->get_future().share();
    auto closed = std::make_shared<std::promise<void>>();
    auto closedFuture = closed->get_future();
    resource->finished = closed;
    auto closing = resource->closing.get_future();
    auto executed = std::make_shared<std::promise<void>>();
    worker = std::make_unique<CommandWorker>([resource, executed](const Json&, const std::function<bool()>&) {
        executed->set_value(); return Json();
    }, [] {});
    resource.reset();
    CHECK(worker->submit({{"id", uint64_t(1)}}));
    CHECK(executed->get_future().wait_for(std::chrono::seconds(2)) == std::future_status::ready);
    const auto closeStart = std::chrono::steady_clock::now();
    worker.reset();
    CHECK(std::chrono::steady_clock::now() - closeStart < std::chrono::seconds(1));
    CHECK(closing.wait_for(std::chrono::seconds(2)) == std::future_status::ready);
    closeGate->set_value();
    CHECK(closedFuture.wait_for(std::chrono::seconds(2)) == std::future_status::ready);
}
