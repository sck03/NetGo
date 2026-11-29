#include "remote_owned_worker.hpp"
#include "test_check.hpp"
#include <future>
#include <vector>
#include <iostream>
using namespace netgo::remote;
int main() {
    auto release = std::make_shared<std::promise<void>>();
    auto wait = release->get_future().share();
    auto owned = std::make_shared<int>(42);
    std::weak_ptr<int> lifetime = owned;
    {
        OwnedWorker worker;
        CHECK(worker.start([owned, wait] { wait.wait(); CHECK(*owned == 42); }));
        owned.reset();
        auto start = std::chrono::steady_clock::now();
        CHECK(!worker.finish(std::chrono::milliseconds(20)));
        CHECK(std::chrono::steady_clock::now() - start < std::chrono::seconds(1));
    }
    CHECK(!lifetime.expired());
    release->set_value();
    auto deadline = std::chrono::steady_clock::now() + std::chrono::seconds(2);
    while (!lifetime.expired() && std::chrono::steady_clock::now() < deadline) std::this_thread::yield();
    CHECK(lifetime.expired());
    release = std::make_shared<std::promise<void>>();
    wait = release->get_future().share();
    std::vector<std::unique_ptr<OwnedWorker>> workers;
    for (unsigned i=0; i<16; ++i) {
        auto worker = std::make_unique<OwnedWorker>();
        CHECK(worker->start([wait] { wait.wait(); }));
        workers.push_back(std::move(worker));
    }
    OwnedWorker excess;
    CHECK(!excess.start([] {}));
    release->set_value();
    for (auto& worker : workers) CHECK(worker->finish(std::chrono::seconds(2)));
    CHECK(excess.start([] {}));
    CHECK(excess.finish(std::chrono::seconds(2)));
    std::cout << "PASS bounded IO ownership, abandoned owner and capacity recovery\n";
}
