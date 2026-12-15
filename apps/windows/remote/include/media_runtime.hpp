#pragma once
#include <mutex>

namespace netgo::video {
// One owner per process, outliving all video workers. VPN-only use never starts MF.
class MediaRuntime final {
    friend class MediaWorker;
    std::mutex mutex_;
    bool started_ = false;
    void start();

  public:
    ~MediaRuntime();
};
} // namespace netgo::video
