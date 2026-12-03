#pragma once
#include "common.hpp"

namespace netgo {
UINT remoteShutdownMessage();
std::wstring remoteWindowClass(const std::string& site);
class RemoteProcess {
    Handle job_, process_;
    std::string site_, pendingSite_;
    Clock::time_point stopDeadline_{};
    void start(const std::string& site);
    void requestStop();
public:
    ~RemoteProcess();
    void launch(const std::string& site);
    void stop();
    void poll();
};
}
