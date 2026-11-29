#pragma once
#include "remote_exchange.hpp"
#include "remote_owned_worker.hpp"
#include <atomic>
#include <condition_variable>
#include <memory>

namespace netgo::remote {
// IO state owns handles and bounded queues. The event callback belongs only to
// the media owner and is never captured by a worker that may outlive it.
class AsyncExchange {
    using Json = nlohmann::json;
    struct State;
    std::shared_ptr<State> state_;
    std::function<void(const Json&)> event_;
    OwnedWorker worker_;
    std::atomic_bool reset_{false};
    void events();
    void cancelIO();
    void notify();
public:
    explicit AsyncExchange(std::function<void(const Json&)> event);
    ~AsyncExchange();
    bool push(const Json& command);
    Json next(uint32_t caps);
    void receive(Json reply);
    void cancel();
    void reset() noexcept;
};
}
