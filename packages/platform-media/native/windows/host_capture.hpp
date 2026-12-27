#pragma once
#include "desktop_capture.hpp"
#include "gpu_encoder.hpp"
#include "host_input.hpp"
#include "remote_capture_pacing.hpp"
#include "remote_transport.hpp"
#include "video_codec.hpp"
#include <atomic>
#include <deque>
#include <functional>
#include <d3d11.h>
#include <wrl/client.h>

namespace netgo::desktop {
// One session owns its compact retained picture, codecs and input mapping.
// A requested IDR never needs new desktop damage or a full BGRA copy.
class HostCapture {
    video::MediaRuntime &media_;
    Microsoft::WRL::ComPtr<ID3D11Texture2D> staging_;
    Microsoft::WRL::ComPtr<ID3D11Device> device_;
    bool softwareOnly_ = false;
    Clock::time_point started_ = Clock::now(), lastSubmission_{};
    Clock::time_point forceSince_{};
    unsigned sourceWidth_ = 0, sourceHeight_ = 0;
    void submit(const capture::Surface &surface, bool force);
    void softwareFrame(const capture::Surface &surface, int64_t stamp);
    void fallback();
public:
    enum class EncoderPreference { automatic, software };
    HostCapture(video::MediaRuntime &, remote::VideoProfile, EncoderPreference = EncoderPreference::automatic);
    HostInput input;
    video::Frame frame;
    std::unique_ptr<video::GpuEncoder> gpu;
    std::unique_ptr<video::Codec> software;
    std::atomic_bool keyframeRequested{false};
    const remote::VideoProfile quality;
    remote::CapturePacing pacing;
    std::deque<remote::Message> packets;
    std::string error;
    std::function<bool()> allowed;
    std::function<void(std::string)> status;
    void resetEncoder();
    void enqueue(std::vector<video::Packet> output);
    bool ready();
    void drain();
    bool repeat();
    static void read(void *, const capture::Surface &) noexcept;
};
}
