#include "remote_control.hpp"
#include "remote_control_reply.hpp"
#include "remote_scheduling.hpp"
#include "remote_acquire.hpp"
#include <stdexcept>
#include <cstdlib>

int main() {
    using netgo::remote::cleanup_timeout;
    if (cleanup_timeout("PUT", "/netgo/v2/remote/host", R"({"enabled":false})") != 2000 ||
        cleanup_timeout("DELETE", "/netgo/v2/remote/sessions/id", "") != 2000) std::abort();
    for (auto body : {"", "{", "null", R"({"enabled":true})", R"({"enabled":"false"})", "{}"})
        if (cleanup_timeout("PUT", "/netgo/v2/remote/host", body)) std::abort();
    if (cleanup_timeout("PUT", "/netgo/v2/other", R"({"enabled":false})") ||
        cleanup_timeout("POST", "/netgo/v2/remote/host", R"({"enabled":false})")) std::abort();
    netgo::remote::CommandPacer pacer;
    unsigned commands = 0;
    for (uint64_t ms = 0; ms < 1000; ++ms)
        if (pacer.ready(ms)) commands += netgo::remote::command_burst;
    if (commands != 200 || commands >= netgo::remote::command_rate_limit) std::abort();
    if (!pacer.ready(5000) || pacer.ready(5000)) std::abort();
    for (const auto* code : {"unauthorized", "forbidden", "session_conflict", "remote_user_inactive", "remote_host_unavailable", "not_found", "control_cancelled"}) {
        const std::runtime_error error(code);
        char output[256]{};
        size_t length = 0;
        if (netgo::remote::control_error(error, output, sizeof(output), &length) != 0) std::abort();
        const auto reply = nlohmann::json::parse(output, output + length);
        if (reply.at("error") != code || netgo::remote::transient_control(error)) std::abort();
        if (netgo::remote::control_error(error, output, 1, &length) != -1) std::abort();
    }
    for (const auto* code : {"control_timeout", "control_unreachable", "ipc_failed", "context deadline exceeded", "remote_busy", "control_unavailable", "control_capacity_exceeded", "authentication_refresh_pending"})
        if (!netgo::remote::transient_control(std::runtime_error(code))) std::abort();

    // A committed acquisition whose response was lost is recovered by the same
    // logical operation, without issuing a second server-side session.
    unsigned attempts = 0, pauses = 0, created = 0;
    bool committed = false;
    auto result = netgo::remote::acquire_with_retry([&] {
        ++attempts;
        if (!committed) { committed = true; ++created; throw std::runtime_error("control_unreachable"); }
        return std::string("session-one");
    }, [] { return true; }, [&](unsigned delay) { ++pauses; return delay == 250; });
    if (result != "session-one" || attempts != 2 || created != 1 || pauses != 1) std::abort();
    for (const char* code : {"forbidden", "control_unreachable"}) {
        attempts = pauses = 0;
        try {
            netgo::remote::acquire_with_retry([&]() -> int { ++attempts; throw std::runtime_error(code); },
                [] { return true; }, [&](unsigned) { ++pauses; return true; });
            std::abort();
        } catch (const std::runtime_error& error) {
            if (std::string(error.what()) != code || attempts != (std::string(code) == "forbidden" ? 1u : 3u) || pauses != attempts - 1) std::abort();
        }
    }
    attempts = 0;
    try {
        netgo::remote::acquire_with_retry([&]() -> int { ++attempts; throw std::runtime_error("control_unreachable"); },
            [] { return true; }, [](unsigned) { return false; });
        std::abort();
    } catch (const std::runtime_error& error) {
        if (std::string(error.what()) != "control_cancelled" || attempts != 1) std::abort();
    }
}
