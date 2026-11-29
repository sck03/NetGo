#pragma once
#include "remote_owned_worker.hpp"
#include <cstdint>
#include <deque>
#include <functional>
#include <stdexcept>
#include <utility>
#include <nlohmann/json.hpp>
#ifdef _WIN32
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#endif

namespace netgo::remote {
// Filesystem callbacks own their state and may outlive the media session.
// Platform callbacks that borrow a host context explicitly select Session
// lifetime and are drained before that context can be destroyed.
class CommandWorker {
public:
    enum class Lifetime { Owned, Session };
private:
    using Json = nlohmann::json;
    using Active = std::function<bool()>;
    struct State {
        std::function<Json(const Json&, const Active&)> execute;
        std::function<void()> cleanup;
        std::mutex mutex;
        std::condition_variable wake;
        struct Request { Json value; uint64_t generation; };
        std::deque<Request> requests;
        std::deque<Json> results;
        std::atomic_bool stopped{false};
        std::atomic_uint64_t generation{0};
        bool cancel = false;
        size_t outstanding = 0;
        bool cancellationOutstanding = false;
#ifdef _WIN32
        HANDLE ioThread = nullptr; // Protected by mutex, including handle closure.
#endif
        void cancelIO() {
#ifdef _WIN32
            if (ioThread) CancelSynchronousIo(ioThread);
#endif
        }
        void clean() noexcept { try { cleanup(); } catch (...) {} }
        void run() {
#ifdef _WIN32
            { std::lock_guard lock(mutex); ioThread = OpenThread(THREAD_TERMINATE, FALSE, GetCurrentThreadId()); }
#endif
            try {
                for (;;) {
                    Request work;
                    bool cancelled;
                    {
                        std::unique_lock lock(mutex);
                        wake.wait(lock, [&] { return stopped || cancel || !requests.empty(); });
                        if (stopped) break;
                        cancelled = std::exchange(cancel, false);
                        if (!requests.empty()) { work = std::move(requests.front()); requests.pop_front(); }
                    }
                    if (cancelled) clean();
                    if (work.value.is_null()) continue;
                    Json response = {{"id", work.value.at("id")}, {"_action", ""}};
                    try {
                        response["_action"] = work.value.value("action", "");
                        auto active = [&] { return !stopped && generation == work.generation; };
                        if (!active()) throw std::runtime_error("remote_command_cancelled");
                        response["result"] = execute(work.value, active);
                        if (!active()) throw std::runtime_error("remote_command_cancelled");
                    } catch (const std::exception& e) {
                        clean();
                        response.erase("result");
                        response["error"] = e.what();
                    }
                    std::lock_guard lock(mutex);
                    if (!stopped) results.push_back(std::move(response));
                }
            } catch (...) { stopped = true; }
            clean();
            // Destroy file handles on this thread before announcing completion.
            // A stalled close must not move back onto the session thread.
            execute = {};
            cleanup = {};
#ifdef _WIN32
            std::lock_guard lock(mutex);
            if (ioThread) CloseHandle(std::exchange(ioThread, nullptr));
#endif
        }
    };
    std::shared_ptr<State> state_ = std::make_shared<State>();
    OwnedWorker worker_;
    Lifetime lifetime_;
public:
    CommandWorker(std::function<Json(const Json&, const Active&)> execute, std::function<void()> cleanup,
                  Lifetime lifetime = Lifetime::Owned) : lifetime_(lifetime) {
        state_->execute = std::move(execute);
        state_->cleanup = std::move(cleanup);
    }
    ~CommandWorker() {
        auto& s = *state_;
        { std::lock_guard lock(s.mutex); s.stopped = true; s.requests.clear(); s.cancelIO(); }
        s.wake.notify_one();
        const auto deadline = std::chrono::steady_clock::now() + std::chrono::milliseconds(250);
        while (!worker_.finish(std::chrono::milliseconds(10)) &&
               (lifetime_ == Lifetime::Session || std::chrono::steady_clock::now() < deadline)) {
            std::lock_guard lock(s.mutex);
            s.cancelIO();
        }
    }
    bool submit(Json request) {
        if (!request.is_object() || !request.contains("id") || !request.at("id").is_number_unsigned()) return false;
        auto& s = *state_;
        std::lock_guard lock(s.mutex);
        const auto action = request.find("action");
        const bool cancellation = action != request.end() && action->is_string() && *action == "file.cancel";
        // A reserved cancellation slot drains a full transfer window.
        if (s.stopped || (cancellation ? s.cancellationOutstanding || s.outstanding >= 9 : s.outstanding >= 8)) return false;
        if (!worker_.start([state = state_] { state->run(); })) return false;
        if (cancellation) { s.cancellationOutstanding = true; ++s.generation; s.cancelIO(); }
        s.requests.push_back({std::move(request), s.generation.load()});
        ++s.outstanding;
        s.wake.notify_one();
        return true;
    }
    Json take() {
        auto& s = *state_;
        std::lock_guard lock(s.mutex);
        if (s.results.empty()) return {};
        auto result = std::move(s.results.front()); s.results.pop_front(); --s.outstanding;
        if (result.value("_action", "") == "file.cancel") s.cancellationOutstanding = false;
        return result;
    }
    void cancel() {
        auto& s = *state_;
        std::lock_guard lock(s.mutex);
        s.cancel = true;
        ++s.generation;
        s.cancelIO();
        s.wake.notify_one();
    }
};
}
