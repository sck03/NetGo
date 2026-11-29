#pragma once
#include "common.hpp"
#include <set>

namespace netgo::desktop {
// Owns injected input and releases it when host capture ends or loses authority.
class HostInput {
    std::set<unsigned> keys, buttons;
public:
    int left = 0, top = 0;
    unsigned screenWidth = 0, screenHeight = 0;
    HostInput() = default;
    HostInput(const HostInput &) = delete;
    HostInput &operator=(const HostInput &) = delete;
    ~HostInput();
    void release();
    void apply(const Json &event);
};
}
