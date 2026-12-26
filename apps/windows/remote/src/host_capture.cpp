#include "host_capture.hpp"
#include "remote_h264.hpp"

namespace netgo::desktop {
HostCapture::HostCapture(video::MediaRuntime &media, remote::VideoProfile profile, EncoderPreference preference) : media_(media),
    softwareOnly_(preference == EncoderPreference::software), quality(profile),
    pacing(quality.fps) {}
void HostCapture::resetEncoder() {
    input.release();
    gpu.reset(); software.reset(); staging_.Reset(); frame.nv12.clear();
    device_.Reset(); packets.clear(); error.clear(); forceSince_ = {};
}
void HostCapture::enqueue(std::vector<video::Packet> output) {
    for (auto &packet : output) {
        if (forceSince_ != Clock::time_point{} &&
            packet.timestamp >= std::chrono::duration_cast<std::chrono::nanoseconds>(forceSince_ - started_).count() / 100 &&
            remote::restart_frame(packet.h264)) forceSince_ = {};
        if (packets.size() >= 8) throw Error("remote_encoder_backpressure");
        packets.push_back({remote::Kind::video, std::move(packet.h264)});
    }
}
void HostCapture::fallback() {
    if (gpu) { try { (void)gpu->snapshot(frame); } catch (...) {} }
    gpu.reset(); softwareOnly_ = true; keyframeRequested = true;
    status("硬件编码中断，已切换软件 H.264");
}
void HostCapture::softwareFrame(const capture::Surface &s, int64_t stamp) {
    if (!software) software = std::make_unique<video::Codec>(media_, video::Codec::Mode::encode,
        frame.width, frame.height, quality.fps, pacing.bitrate(quality.bitrate(frame.width, frame.height)));
    if (!staging_) {
        D3D11_TEXTURE2D_DESC desc{}; s.texture->GetDesc(&desc);
        desc.BindFlags = desc.MiscFlags = 0; desc.Usage = D3D11_USAGE_STAGING; desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
        if (FAILED(s.device->CreateTexture2D(&desc, nullptr, &staging_))) throw Error("remote_capture_failed");
    }
    s.context->CopyResource(staging_.Get(), s.texture);
    D3D11_MAPPED_SUBRESOURCE map{};
    if (FAILED(s.context->Map(staging_.Get(), 0, D3D11_MAP_READ, 0, &map))) throw Error("remote_capture_failed");
    try { video::bgra_to_nv12(static_cast<const uint8_t *>(map.pData), s.width, s.height, map.RowPitch, frame.width, frame.height, frame); }
    catch (...) { s.context->Unmap(staging_.Get(), 0); throw; }
    s.context->Unmap(staging_.Get(), 0);
    enqueue(software->encode(frame, stamp));
}
void HostCapture::submit(const capture::Surface &s, bool force) {
    if (!allowed()) throw Error("remote_closed");
    const auto stamp = std::chrono::duration_cast<std::chrono::nanoseconds>(Clock::now() - started_).count() / 100;
    if (!gpu && !software && !softwareOnly_) {
        try {
            gpu = std::make_unique<video::GpuEncoder>(media_, s, frame.width, frame.height, quality.fps,
                pacing.bitrate(quality.bitrate(frame.width, frame.height)));
            status("编码：GPU 直接硬件 H.264");
        } catch (...) { softwareOnly_ = true; status("硬件编码不可用，使用软件 H.264"); }
    }
    if (gpu) {
        try {
            if (force && forceSince_ == Clock::time_point{}) forceSince_ = Clock::now();
            if (force && !gpu->requestKeyframe()) {
                fallback();
            }
            if (gpu) {
                if (!gpu->submit(s, stamp)) return;
                lastSubmission_ = Clock::now(); keyframeRequested = false; return;
            }
        } catch (...) { fallback(); }
    }
    if (force && software && !software->requestKeyframe()) software.reset();
    softwareFrame(s, stamp);
    lastSubmission_ = Clock::now(); keyframeRequested = false;
}
bool HostCapture::ready() {
    if (!gpu) return true;
    try { return gpu->reserveInput(); }
    catch (...) { fallback(); return true; }
}
void HostCapture::drain() {
    if (!gpu) return;
    try { enqueue(gpu->drain()); }
    catch (...) { fallback(); }
}
bool HostCapture::repeat() {
    const auto now = Clock::now();
    const bool stalled = gpu && gpu->pending() && lastSubmission_ != Clock::time_point{} && now - lastSubmission_ >= std::chrono::seconds(1);
    const bool ignored = forceSince_ != Clock::time_point{} && now - forceSince_ >= std::chrono::milliseconds(500);
    if (!keyframeRequested && !stalled && !ignored) return false;
    if (stalled || ignored) fallback();
    if (!ready()) return false;
    if (!allowed()) throw Error("remote_closed");
    const auto stamp = std::chrono::duration_cast<std::chrono::nanoseconds>(now - started_).count() / 100;
    if (gpu) {
        try {
            if (forceSince_ == Clock::time_point{}) forceSince_ = now;
            if (gpu->requestKeyframe() && gpu->repeat(stamp)) {
                keyframeRequested = false; lastSubmission_ = now; return true;
            }
            fallback();
        } catch (...) { fallback(); }
    }
    if (frame.nv12.empty()) return false;
    if (software && !software->requestKeyframe()) software.reset();
    if (!software) software = std::make_unique<video::Codec>(media_, video::Codec::Mode::encode,
        frame.width, frame.height, quality.fps, pacing.bitrate(quality.bitrate(frame.width, frame.height)));
    enqueue(software->encode(frame, stamp));
    keyframeRequested = false; lastSubmission_ = now; forceSince_ = {};
    return true;
}
void HostCapture::read(void *ctx, const capture::Surface &s) noexcept {
    auto &c = *static_cast<HostCapture *>(ctx);
    try {
        if (c.sourceWidth_ != s.width || c.sourceHeight_ != s.height || (c.device_ && c.device_.Get() != s.device)) c.resetEncoder();
        c.sourceWidth_ = s.width; c.sourceHeight_ = s.height;
        if (!c.frame.width) { const auto size = video::fit_size(s.width, s.height); c.frame.width = size.width; c.frame.height = size.height; }
        c.device_ = s.device;
        c.input.left = s.desktop_left; c.input.top = s.desktop_top;
        c.input.screenWidth = s.width; c.input.screenHeight = s.height;
        c.submit(s, c.keyframeRequested.load());
    } catch (const std::exception &e) { c.error = e.what(); }
}
}
