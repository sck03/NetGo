#pragma once
#include "common.hpp"
#include <atomic>
#include <functional>
#include <future>

namespace netgo::desktop {
class DirectDevice;
struct ConsentRequest {
    std::string user;
    uint32_t caps = 0;
    int64_t expires = 0;
    std::promise<bool> result;
    std::atomic_bool expired = false;
};
// Called on the UI thread. The promise publishes the grant deadline to the host.
bool confirmConsent(HWND owner, DirectDevice *device, ConsentRequest &request,
                    const std::function<bool()> &running, std::string &error);
}
