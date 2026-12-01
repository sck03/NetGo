#include "connection_policy.hpp"
#include <nlohmann/json.hpp>
#include <fstream>
#include <iostream>
#include <stdexcept>

int main(int argc, char** argv) {
    if (argc != 2) return 2;
    try {
        std::ifstream input(argv[1]);
        auto fixture = nlohmann::json::parse(input);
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
            if (netgo::remoteAllowed(c.at("method"),c.at("path")) != c.at("allow"))
                throw std::runtime_error("path contract: " + c.at("path").get<std::string>());
        }
        std::cout << "PASS shared refresh, remote lifecycle and path contract\n";
    } catch (const std::exception& error) { std::cerr << error.what() << '\n'; return 1; }
}
