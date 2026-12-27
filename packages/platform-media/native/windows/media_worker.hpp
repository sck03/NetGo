#pragma once
#include "media_runtime.hpp"

namespace netgo::video {
// COM belongs to the codec thread, unlike the shared Media Foundation runtime.
class MediaWorker final {
  public:
    explicit MediaWorker(MediaRuntime &runtime);
    MediaWorker(const MediaWorker &) = delete;
    MediaWorker &operator=(const MediaWorker &) = delete;
    ~MediaWorker();
};
} // namespace netgo::video
