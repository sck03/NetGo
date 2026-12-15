#include "media_worker.hpp"
#include <windows.h>
#include <mfapi.h>
#include <stdexcept>

namespace netgo::video {
void MediaRuntime::start() {
    std::lock_guard lock(mutex_);
    if (started_) return;
    if (FAILED(MFStartup(MF_VERSION, MFSTARTUP_FULL)))
        throw std::runtime_error("Media Foundation startup failed");
    started_ = true;
}

MediaRuntime::~MediaRuntime() {
    if (started_) MFShutdown();
}

MediaWorker::MediaWorker(MediaRuntime &runtime) {
    if (FAILED(CoInitializeEx(nullptr, COINIT_MULTITHREADED)))
        throw std::runtime_error("codec worker COM initialization failed");
    try {
        runtime.start();
    } catch (...) {
        CoUninitialize();
        throw;
    }
}

MediaWorker::~MediaWorker() { CoUninitialize(); }
} // namespace netgo::video
