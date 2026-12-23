#include "remote_async_exchange.hpp"
#include "netgo_remote.h"
#include <algorithm>
#ifdef _WIN32
#include <windows.h>
#endif

namespace netgo::remote {
namespace {
int64_t monotonicMS() {
    return std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now().time_since_epoch()).count();
}
uint32_t commandCapability(const nlohmann::json& request) {
    auto action = request.value("action", "");
    if (action == "file.begin" || action == "file.write" || action == "file.commit") return NG_REMOTE_UPLOAD;
    if (action == "file.open" || action == "file.read" || action == "file.list") return NG_REMOTE_DOWNLOAD;
    if (action == "file.cancel") return NG_REMOTE_VIEW;
    return NG_REMOTE_CLIPBOARD;
}
}
struct AsyncExchange::State {
    std::mutex mutex_;
    std::condition_variable wake_;
    std::deque<Json> requests_, replies_, events_, cleanup_;
    std::atomic_bool stopped_{true}, cancelled_{false}, submitted_{false};
    uint64_t wakeVersion_ = 0;
    std::atomic_uint32_t caps_{0};
    std::atomic<void*> ioThread_{nullptr};
    std::atomic<int64_t> ioStarted_{0};
    std::string failure_;
    Exchange exchange_;
    State() : exchange_([this](const Json& value) {
        std::lock_guard lock(mutex_);
        if (!value.value("done", false) && !events_.empty() && !events_.back().value("done", false)) events_.back() = value;
        else events_.push_back(value);
    }, [this] { return !cancelled_ && !stopped_ && (caps_.load() & NG_REMOTE_DOWNLOAD); }) {}
    void run() noexcept;
    ~State() {
#ifdef _WIN32
        if (auto handle = ioThread_.load()) CloseHandle(handle);
#endif
    }
};
AsyncExchange::AsyncExchange(std::function<void(const Json&)> event)
    : state_(std::make_shared<State>()), event_(std::move(event)) {}

AsyncExchange::~AsyncExchange() { reset(); }
bool AsyncExchange::push(const Json& command) {
    if (state_->cancelled_) return false;
    bool accepted;
    {
        std::lock_guard lock(state_->mutex_);
        if (state_->cancelled_) return false;
        accepted = state_->exchange_.push(command);
        if (accepted && command.contains("path"))
            state_->cleanup_.push_back({{"action", command.value("action", "")}, {"path", command.at("path")}});
    }
    if (accepted) {
        if (command.value("action", "") == "cancel") cancelIO();
        state_->submitted_ = true;
        notify();
    }
    return accepted;
}
void AsyncExchange::notify() {
    { std::lock_guard lock(state_->mutex_); ++state_->wakeVersion_; }
    state_->wake_.notify_one();
}
void AsyncExchange::cancelIO() {
#ifdef _WIN32
    std::lock_guard lock(state_->mutex_);
    if (auto thread = state_->ioThread_.load()) CancelSynchronousIo(thread);
#endif
}
void AsyncExchange::events() {
    std::unique_lock lock(state_->mutex_);
    if (state_->events_.empty()) return;
    std::deque<Json> values;
    {
        values.swap(state_->events_);
        for (const auto& value : values) if (value.value("done", false) && value.contains("path")) {
            auto item = std::find_if(state_->cleanup_.begin(), state_->cleanup_.end(), [&](const Json& pending) {
                return pending.at("path") == value.at("path") && pending.at("action") == value.at("action");
            });
            if (item != state_->cleanup_.end()) state_->cleanup_.erase(item);
        }
    }
    ++state_->wakeVersion_;
    lock.unlock();
    state_->wake_.notify_one();
    for (const auto& value : values) event_(value);
}
AsyncExchange::Json AsyncExchange::next(uint32_t caps) {
    if (state_->cancelled_ || !state_->submitted_) return {};
    auto previous = state_->caps_.exchange(caps);
    const auto started = state_->ioStarted_.load();
    if ((previous & ~caps) || (started && monotonicMS() - started >= 10000)) cancelIO();
    if (previous != caps) notify();
    if (!worker_.started()) {
        state_->stopped_ = false;
        if (!worker_.start([state = state_] { state->run(); })) {
            state_->stopped_ = true;
            state_->submitted_ = false;
            state_->exchange_.reset();
            events();
            return {};
        }
    }
    events();
    std::lock_guard lock(state_->mutex_);
    if (!state_->failure_.empty()) throw std::runtime_error(state_->failure_);
    // Capabilities may have changed while IO was running. Never transmit an old
    // authorized request after revocation; its pending ID expires into file.cancel.
    while (!state_->requests_.empty() && !(caps & commandCapability(state_->requests_.front()))) {
        state_->requests_.pop_front(); ++state_->wakeVersion_; state_->wake_.notify_one();
    }
    if (state_->requests_.empty()) return {};
    auto result = std::move(state_->requests_.front()); state_->requests_.pop_front();
    ++state_->wakeVersion_; state_->wake_.notify_one();
    return result;
}
void AsyncExchange::receive(Json reply) {
    std::lock_guard lock(state_->mutex_);
    // At most eight issued requests plus the timeout cancellation can be outstanding.
    if (state_->replies_.size() >= 16) throw std::runtime_error("remote_command_overflow");
    state_->replies_.push_back(std::move(reply)); ++state_->wakeVersion_; state_->wake_.notify_one();
}
void AsyncExchange::State::run() noexcept {
#ifdef _WIN32
    ioThread_ = OpenThread(THREAD_TERMINATE, FALSE, GetCurrentThreadId());
#endif
    try {
        while (!stopped_ && !cancelled_) {
            std::deque<Json> replies;
            uint64_t version;
            { std::lock_guard lock(mutex_); version = wakeVersion_; replies.swap(replies_); }
            for (const auto& reply : replies) {
                if (stopped_) break;
                ioStarted_ = monotonicMS();
                exchange_.receive(reply);
                ioStarted_ = 0;
            }
            bool backpressure = false;
            for (unsigned count = 0; count < 8 && !stopped_; ++count) {
                { std::lock_guard lock(mutex_); if (requests_.size() >= 8 || events_.size() >= 16) { backpressure = true; break; } }
                ioStarted_ = monotonicMS();
                auto request = exchange_.next(caps_);
                ioStarted_ = 0;
                if (request.is_null()) break;
                std::lock_guard lock(mutex_);
                if (!stopped_) requests_.push_back(std::move(request));
            }
            const auto deadline = backpressure ? std::chrono::steady_clock::time_point::max() : exchange_.wakeAt();
            std::unique_lock lock(mutex_);
            const auto ready = [this, version] { return stopped_ || cancelled_ || wakeVersion_ != version; };
            if (deadline == std::chrono::steady_clock::time_point::max()) wake_.wait(lock, ready);
            else wake_.wait_until(lock, deadline, ready);
        }
    } catch (const std::exception& error) {
        std::lock_guard lock(mutex_); failure_ = error.what();
    }
    exchange_.reset();
    ioStarted_ = 0;
    wake_.notify_all();
}
void AsyncExchange::reset() noexcept {
    if (reset_.exchange(true)) return;
    cancel();
    bool finished = true;
    if (worker_.started()) {
        const auto deadline = std::chrono::steady_clock::now() + std::chrono::milliseconds(250);
        do {
            cancelIO();
            finished = worker_.finish(std::chrono::milliseconds(20));
        } while (!finished && std::chrono::steady_clock::now() < deadline);
    } else state_->exchange_.reset();
    try { events(); } catch (...) {}
    if (!finished) {
        std::deque<Json> cleanup;
        { std::lock_guard lock(state_->mutex_); cleanup.swap(state_->cleanup_); }
        // Cancellation is final for the UI and wire protocol. The isolated task
        // retains blocked handles; commit still checks its cancelled authority.
        for (auto& value : cleanup) {
            value["done"] = true; value["error"] = "remote_file_io_timeout";
            try { event_(value); } catch (...) {}
        }
    }
}
void AsyncExchange::cancel() {
    state_->cancelled_ = true; state_->stopped_ = true; state_->caps_ = 0;
    notify(); cancelIO();
}
}
