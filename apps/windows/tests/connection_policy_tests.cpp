#include "connection_policy.hpp"
#include <nlohmann/json.hpp>
#include <fstream>
#include <iostream>
#include <stdexcept>

int main(int argc, char** argv) {
    if (argc != 2) return 2;
    try {
        netgo::StartupLogin startup;
        startup.arm("site");
        if (!startup.credentials("site", "alice") || startup.credentials("site", "bob") ||
            startup.take("site", "site") != "alice" || !startup.take("site", "site").empty())
            throw std::runtime_error("startup login not one-shot");
        startup.arm("site"); startup.credentials("site", "alice"); startup.cancel();
        if (!startup.take("site", "site").empty() || startup.credentials("site", "alice"))
            throw std::runtime_error("edit did not cancel startup");
        startup.arm("site"); startup.credentials("site", "alice");
        if (!startup.take("site", "other").empty() || !startup.take("site", "site").empty())
            throw std::runtime_error("stale site triggered login");
        if (netgo::sameRecoveryAccount("", "") || netgo::sameRecoveryAccount("alice", "bob") ||
            !netgo::sameRecoveryAccount("alice", "alice")) throw std::runtime_error("recovery changed account");
        std::ifstream input(argv[1]);
        auto fixture = nlohmann::json::parse(input);
        for (int failedStep : {0, 1, 2}) {
            netgo::EngineRestore restore;
            restore.require();
            int attempts = 0;
            auto apply = [&] {
                ++attempts;
                for (int step = 0; step < 3; ++step)
                    if (attempts == 1 && step == failedStep) throw std::runtime_error("interrupted");
            };
            try { restore.retry(apply); } catch (const std::runtime_error&) {}
            restore.retry(apply);
            restore.retry(apply);
            if (attempts != 2) throw std::runtime_error("partial restore was lost or repeated");
        }
        auto instant = [](int64_t seconds) { return std::chrono::system_clock::time_point(std::chrono::seconds(seconds)); };
        for (const auto& c : fixture.at("refresh")) {
            auto got = netgo::nextAuthRefresh(instant(c.at("now")),instant(c.at("previous")),instant(c.at("expires")));
            if (got != instant(c.at("next"))) throw std::runtime_error(c.at("name"));
        }
        for (const auto& c : fixture.at("states")) {
            const std::string state = c.at("state");
            auto active = netgo::remoteActiveState(state);
            if (active != c.at("active") || (active && state != "recovering") != c.at("ready"))
                throw std::runtime_error("state contract: " + state);
        }
        for (const auto& c : fixture.at("paths")) {
            if (netgo::remoteAllowed(c.at("method").get_ref<const std::string&>(),
                                     c.at("path").get_ref<const std::string&>()) != c.at("allow"))
                throw std::runtime_error("path contract: " + c.at("path").get<std::string>());
        }
        const std::string page = "/netgo/v2/remote?after=";
        if (netgo::remoteAllowed("GET", page) || !netgo::remoteAllowed("GET", page + std::string(128, 'a')) ||
            netgo::remoteAllowed("GET", page + std::string(129, 'a')) || netgo::remoteAllowed("GET", page + "a%26b") ||
            netgo::validSiteID(".hidden") || netgo::validSiteID("a/b") || netgo::validErrorCode("err-code"))
            throw std::runtime_error("invalid protocol token");
        std::cout << "PASS shared refresh, remote lifecycle and path contract\n";
    } catch (const std::exception& error) { std::cerr << error.what() << '\n'; return 1; }
}
