#include "gpu_encoder.hpp"
#include "media_worker.hpp"
#include <windows.h>
#include <d3d11.h>
#include <d3d10.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mferror.h>
#include <mftransform.h>
#include "encoder_control.hpp"
#include "remote_h264.hpp"
#include <stdexcept>
#include <cstdio>
#include <chrono>
#include <thread>
using Microsoft::WRL::ComPtr;
namespace netgo::video {
namespace {
void check(HRESULT hr, const char *op) {
    if (FAILED(hr)) {
        char text[160];
        std::snprintf(text, sizeof(text), "%s HRESULT=0x%08lx", op, static_cast<unsigned long>(hr));
        throw std::runtime_error(text);
    }
}
ComPtr<IMFMediaType> media(GUID format, uint32_t w, uint32_t h, uint32_t fps) {
    ComPtr<IMFMediaType> t;
    check(MFCreateMediaType(&t), "gpu type");
    check(t->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video), "gpu major");
    check(t->SetGUID(MF_MT_SUBTYPE, format), "gpu subtype");
    t->SetUINT64(MF_MT_FRAME_SIZE, (UINT64(w) << 32) | h);
    t->SetUINT64(MF_MT_FRAME_RATE, (UINT64(fps) << 32) | 1);
    t->SetUINT64(MF_MT_PIXEL_ASPECT_RATIO, (UINT64(1) << 32) | 1);
    t->SetUINT32(MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive);
    return t;
}
} // namespace
struct GpuEncoder::Impl {
    uint32_t width, height, fps, sourceWidth, sourceHeight;
    unsigned need = 0, outstanding = 0;
    MediaWorker worker;
    ComPtr<ID3D11Device> device;
    ComPtr<ID3D11VideoDevice> video;
    ComPtr<ID3D11VideoContext> context;
    ComPtr<ID3D11VideoProcessorEnumerator> enumerator;
    ComPtr<ID3D11VideoProcessor> processor;
    ComPtr<IMFDXGIDeviceManager> manager;
    ComPtr<IMFTransform> encoder;
    ComPtr<IMFMediaEventGenerator> events;
    ComPtr<IMFVideoSampleAllocatorEx> samples;
    ComPtr<IMFSample> reserved;
    ComPtr<ID3D11Texture2D> latest;
    ComPtr<ID3D11DeviceContext> copy;
    remote::EncoderHeaders headers;
    Impl(MediaRuntime &runtime, const capture::Surface &s, uint32_t w, uint32_t h, uint32_t rate, uint32_t bitrate)
        : width(w), height(h), fps(rate), sourceWidth(s.width), sourceHeight(s.height), worker(runtime), device(s.device) {
        try {
            copy = s.context;
            ComPtr<ID3D10Multithread> multithread;
            check(s.context->QueryInterface(IID_PPV_ARGS(&multithread)), "gpu multithread protection");
            multithread->SetMultithreadProtected(TRUE);
            check(device.As(&video), "gpu video device");
            check(s.context->QueryInterface(IID_PPV_ARGS(&context)), "gpu video context");
            D3D11_VIDEO_PROCESSOR_CONTENT_DESC d{};
            d.InputFrameFormat = D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE;
            d.InputWidth = s.width;
            d.InputHeight = s.height;
            d.OutputWidth = w;
            d.OutputHeight = h;
            d.InputFrameRate = {rate, 1};
            d.OutputFrameRate = {rate, 1};
            d.Usage = D3D11_VIDEO_USAGE_PLAYBACK_NORMAL;
            check(video->CreateVideoProcessorEnumerator(&d, &enumerator), "gpu processor enumeration");
            check(video->CreateVideoProcessor(enumerator.Get(), 0, &processor), "gpu processor");
            UINT token = 0;
            check(MFCreateDXGIDeviceManager(&token, &manager), "gpu device manager");
            check(manager->ResetDevice(device.Get(), token), "gpu bind device");
            MFT_REGISTER_TYPE_INFO in{MFMediaType_Video, MFVideoFormat_NV12},
                out{MFMediaType_Video, MFVideoFormat_H264};
            IMFActivate **choices = nullptr;
            UINT32 count = 0;
            check(MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
                            &in, &out, &choices, &count),
                  "hardware codec discovery");
            auto releaseChoices = [count](IMFActivate **list) {
                for (UINT32 i = 0; i < count; ++i)
                    list[i]->Release();
                CoTaskMemFree(list);
            };
            std::unique_ptr<IMFActivate *, decltype(releaseChoices)> choiceOwner(choices, releaseChoices);
            for (UINT32 i = 0; i < count; ++i) {
                if (!encoder) {
                    ComPtr<IMFTransform> candidate;
                    if (SUCCEEDED(choices[i]->ActivateObject(IID_PPV_ARGS(&candidate)))) {
                        ComPtr<IMFAttributes> attrs;
                        UINT32 aware = 0, async = 0;
                        if (SUCCEEDED(candidate->GetAttributes(&attrs)) &&
                            SUCCEEDED(attrs->GetUINT32(MF_SA_D3D11_AWARE, &aware)) && aware &&
                            SUCCEEDED(attrs->GetUINT32(MF_TRANSFORM_ASYNC, &async)) && async &&
                            SUCCEEDED(attrs->SetUINT32(MF_TRANSFORM_ASYNC_UNLOCK, TRUE)) &&
                            SUCCEEDED(candidate->ProcessMessage(
                                MFT_MESSAGE_SET_D3D_MANAGER, reinterpret_cast<ULONG_PTR>(manager.Get())))) {
                            auto compressed = media(MFVideoFormat_H264, w, h, rate);
                            compressed->SetUINT32(MF_MT_AVG_BITRATE, bitrate);
                            compressed->SetUINT32(MF_MT_MPEG2_PROFILE, 66);
                            auto raw = media(MFVideoFormat_NV12, w, h, rate);
                            raw->SetUINT32(MF_MT_DEFAULT_STRIDE, w);
                            raw->SetUINT32(MF_MT_SAMPLE_SIZE, w * h * 3 / 2);
                            attrs->SetUINT32(MF_LOW_LATENCY, TRUE);
                            if (SUCCEEDED(candidate->SetOutputType(0, compressed.Get(), 0)) &&
                                SUCCEEDED(candidate->SetInputType(0, raw.Get(), 0)) &&
                                SUCCEEDED(candidate.As(&events)))
                                encoder = candidate;
                        }
                    }
                }
            }
            if (!encoder)
                throw std::runtime_error("gpu_h264_encoder_unavailable");
            check(MFCreateVideoSampleAllocatorEx(IID_PPV_ARGS(&samples)), "gpu sample pool");
            check(samples->SetDirectXManager(manager.Get()), "gpu pool device");
            ComPtr<IMFAttributes> poolOptions;
            check(MFCreateAttributes(&poolOptions, 2), "gpu pool options");
            check(poolOptions->SetUINT32(MF_SA_D3D11_BINDFLAGS, D3D11_BIND_RENDER_TARGET), "gpu pool flags");
            check(poolOptions->SetUINT32(MF_SA_BUFFERS_PER_SAMPLE, 1), "gpu pool buffers");
            auto raw = media(MFVideoFormat_NV12, w, h, rate);
            check(samples->InitializeSampleAllocatorEx(4, 8, poolOptions.Get(), raw.Get()), "gpu pool initialize");
            check(encoder->ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0), "gpu begin");
            check(encoder->ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0), "gpu stream");
            // Desktop Duplication may not produce another surface for a static screen.
            // Wait boundedly for the first input slot instead of losing that first frame.
            auto deadline = std::chrono::steady_clock::now() + std::chrono::milliseconds(500);
            while (std::chrono::steady_clock::now() < deadline) {
                drain();
                if (reserveInput()) break;
                std::this_thread::sleep_for(std::chrono::milliseconds(1));
            }
            if (!reserved)
                throw std::runtime_error("gpu_encoder_not_ready");
        } catch (...) {
            cleanup();
            throw;
        }
    }
    ~Impl() { cleanup(); }
    void cleanup() {
        if (encoder) {
            encoder->ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            encoder->ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
        }
        events.Reset();
        encoder.Reset();
        reserved.Reset();
        if (samples) samples->UninitializeSampleAllocator();
        samples.Reset();
        manager.Reset();
        processor.Reset();
        enumerator.Reset();
        context.Reset();
        video.Reset();
        device.Reset();
    }
    std::vector<Packet> drain() {
        std::vector<Packet> result;
        for (unsigned i = 0; i < 32; ++i) {
            ComPtr<IMFMediaEvent> event;
            auto hr = events->GetEvent(MF_EVENT_FLAG_NO_WAIT, &event);
            if (hr == MF_E_NO_EVENTS_AVAILABLE)
                break;
            check(hr, "gpu event");
            HRESULT status = S_OK;
            check(event->GetStatus(&status), "gpu event status");
            check(status, "gpu encoder failure");
            MediaEventType kind{};
            check(event->GetType(&kind), "gpu event type");
            if (kind == METransformNeedInput) {
                need = std::min(need + 1, 4u);
                continue;
            }
            if (kind != METransformHaveOutput)
                continue;
            MFT_OUTPUT_STREAM_INFO info{};
            check(encoder->GetOutputStreamInfo(0, &info), "gpu output info");
            MFT_OUTPUT_DATA_BUFFER output{};
            ComPtr<IMFSample> sample;
            if (!(info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES)) {
                check(MFCreateSample(&sample), "gpu output sample");
                ComPtr<IMFMediaBuffer> memory;
                auto capacity = std::max<DWORD>(info.cbSize, max_packet_size);
                if (capacity > 16 * 1024 * 1024)
                    throw std::runtime_error("gpu_output_too_large");
                check(MFCreateMemoryBuffer(capacity, &memory), "gpu output buffer");
                sample->AddBuffer(memory.Get());
                output.pSample = sample.Get();
            }
            DWORD flags = 0;
            hr = encoder->ProcessOutput(0, 1, &output, &flags);
            if (output.pEvents)
                output.pEvents->Release();
            if (output.pSample && output.pSample != sample.Get())
                sample.Attach(output.pSample);
            check(hr, "gpu output");
            if (!sample)
                throw std::runtime_error("gpu_empty_output");
            ComPtr<IMFMediaBuffer> buffer;
            check(sample->ConvertToContiguousBuffer(&buffer), "gpu bitstream");
            BYTE *data = nullptr;
            DWORD size = 0;
            check(buffer->Lock(&data, nullptr, &size), "gpu output lock");
            if (size > max_packet_size) {
                buffer->Unlock();
                throw std::runtime_error("gpu_output_too_large");
            }
            Packet packet;
            try {
                packet.h264.assign(data, data + size);
            } catch (...) {
                buffer->Unlock();
                throw;
            }
            buffer->Unlock();
            LONGLONG stamp = 0;
            sample->GetSampleTime(&stamp);
            packet.timestamp = stamp;
            headers.complete(packet.h264, max_packet_size);
            result.push_back(std::move(packet));
            if (outstanding)
                --outstanding;
        }
        return result;
    }
    bool reserveInput() {
        if (reserved) return true;
        if (!need || outstanding >= 4)
            return false;
        // The MF allocator recycles only released samples. At most eight NV12
        // surfaces exist, including those retained by the asynchronous encoder.
        const auto allocated = samples->AllocateSample(&reserved);
        if (allocated == MF_E_SAMPLEALLOCATOR_EMPTY) return false;
        check(allocated, "gpu pooled sample");
        return true;
    }
    bool submit(const capture::Surface *surfaceInput, int64_t stamp) {
        if (surfaceInput && (surfaceInput->device != device.Get() || surfaceInput->width != sourceWidth || surfaceInput->height != sourceHeight))
            throw std::runtime_error("gpu_display_changed");
        if (!surfaceInput && !latest) return false;
        if (!reserveInput()) return false;
        auto sample = std::move(reserved);
        ComPtr<IMFMediaBuffer> buffer;
        check(sample->GetBufferByIndex(0, &buffer), "gpu sample buffer");
        ComPtr<IMFDXGIBuffer> surface;
        check(buffer.As(&surface), "gpu sample DXGI buffer");
        ComPtr<ID3D11Texture2D> target;
        check(surface->GetResource(IID_PPV_ARGS(&target)), "gpu NV12 surface");
        UINT subresource = 0;
        check(surface->GetSubresourceIndex(&subresource), "gpu sample subresource");
        D3D11_TEXTURE2D_DESC description{};
        target->GetDesc(&description);
        if (surfaceInput) {
        const auto &s = *surfaceInput;
        D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC id{};
        id.ViewDimension = D3D11_VPIV_DIMENSION_TEXTURE2D;
        ComPtr<ID3D11VideoProcessorInputView> input;
        check(video->CreateVideoProcessorInputView(s.texture, enumerator.Get(), &id, &input),
              "gpu input view");
        D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC od{};
        if (description.ArraySize > 1) {
            od.ViewDimension = D3D11_VPOV_DIMENSION_TEXTURE2DARRAY;
            od.Texture2DArray.MipSlice = subresource % description.MipLevels;
            od.Texture2DArray.FirstArraySlice = subresource / description.MipLevels;
            od.Texture2DArray.ArraySize = 1;
        } else {
            od.ViewDimension = D3D11_VPOV_DIMENSION_TEXTURE2D;
            od.Texture2D.MipSlice = subresource;
        }
        ComPtr<ID3D11VideoProcessorOutputView> output;
        check(video->CreateVideoProcessorOutputView(target.Get(), enumerator.Get(), &od, &output),
              "gpu output view");
        RECT source{0, 0, LONG(s.width), LONG(s.height)}, dest{0, 0, LONG(width), LONG(height)};
        context->VideoProcessorSetStreamSourceRect(processor.Get(), 0, TRUE, &source);
        context->VideoProcessorSetStreamDestRect(processor.Get(), 0, TRUE, &dest);
        context->VideoProcessorSetOutputTargetRect(processor.Get(), TRUE, &dest);
        D3D11_VIDEO_PROCESSOR_STREAM stream{};
        stream.Enable = TRUE;
        stream.pInputSurface = input.Get();
        check(context->VideoProcessorBlt(processor.Get(), output.Get(), 0, 1, &stream),
              "gpu color conversion");
        if (!latest) {
            description.ArraySize = description.MipLevels = 1;
            description.BindFlags = description.MiscFlags = description.CPUAccessFlags = 0;
            description.Usage = D3D11_USAGE_DEFAULT;
            check(device->CreateTexture2D(&description, nullptr, &latest), "gpu retained frame");
        }
        copy->CopySubresourceRegion(latest.Get(), 0, 0, 0, 0, target.Get(), subresource, nullptr);
        } else copy->CopySubresourceRegion(target.Get(), subresource, 0, 0, 0, latest.Get(), 0, nullptr);
        check(sample->SetSampleTime(stamp), "gpu sample timestamp");
        check(sample->SetSampleDuration(10000000 / fps), "gpu sample duration");
        check(encoder->ProcessInput(0, sample.Get(), 0), "gpu encode");
        --need;
        ++outstanding;
        return true;
    }
    bool snapshot(Frame &frame) {
        if (!latest) return false;
        D3D11_TEXTURE2D_DESC d{}; latest->GetDesc(&d);
        d.Usage = D3D11_USAGE_STAGING; d.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
        ComPtr<ID3D11Texture2D> staging;
        check(device->CreateTexture2D(&d, nullptr, &staging), "gpu recovery staging");
        copy->CopyResource(staging.Get(), latest.Get());
        D3D11_MAPPED_SUBRESOURCE mapped{};
        check(copy->Map(staging.Get(), 0, D3D11_MAP_READ, 0, &mapped), "gpu recovery map");
        try {
            const auto *data = static_cast<const uint8_t *>(mapped.pData);
            copy_nv12({width, height, mapped.RowPitch, {data, size_t(mapped.RowPitch) * height},
                {data + size_t(mapped.RowPitch) * d.Height, size_t(mapped.RowPitch) * (height / 2)}}, frame);
        } catch (...) { copy->Unmap(staging.Get(), 0); throw; }
        copy->Unmap(staging.Get(), 0);
        return true;
    }
};
bool GpuEncoder::setBitrate(uint32_t bitrate) { return changeBitrate(impl_->encoder.Get(), bitrate); }
bool GpuEncoder::requestKeyframe() noexcept { return forceKeyframe(impl_->encoder.Get()); }
GpuEncoder::GpuEncoder(MediaRuntime &runtime, const capture::Surface &s, uint32_t w, uint32_t h, uint32_t fps, uint32_t rate)
    : impl_(std::make_unique<Impl>(runtime, s, w, h, fps, rate)) {}
GpuEncoder::~GpuEncoder() = default;
bool GpuEncoder::reserveInput() { return impl_->reserveInput(); }
bool GpuEncoder::submit(const capture::Surface &s, int64_t stamp) {
    return impl_->submit(&s, stamp);
}
bool GpuEncoder::pending() const { return impl_->outstanding != 0; }
bool GpuEncoder::repeat(int64_t stamp) { return impl_->submit(nullptr, stamp); }
bool GpuEncoder::snapshot(Frame &frame) { return impl_->snapshot(frame); }
std::vector<Packet> GpuEncoder::drain() { return impl_->drain(); }
} // namespace netgo::video
