#pragma once
#include "video_codec.hpp"
#include "desktop_capture.hpp"
namespace netgo::video {
class GpuEncoder {
  public:
    GpuEncoder(MediaRuntime &, const capture::Surface &, uint32_t width, uint32_t height, uint32_t fps, uint32_t bitrate);
    ~GpuEncoder();
    GpuEncoder(const GpuEncoder &) = delete;
    // Drain first, then reserve a pooled sample before acquiring a desktop
    // update. A busy encoder must not consume the last update of a static screen.
    [[nodiscard]] bool reserveInput();
    [[nodiscard]] bool submit(const capture::Surface &, int64_t timestamp);
    bool pending() const;
    bool repeat(int64_t timestamp);
    bool snapshot(Frame &);
    bool requestKeyframe() noexcept;
    std::vector<Packet> drain();
    bool setBitrate(uint32_t bitrate);

  private:
    struct Impl;
    std::unique_ptr<Impl> impl_;
};
} // namespace netgo::video
