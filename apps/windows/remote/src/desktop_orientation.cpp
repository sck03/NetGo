#include "desktop_orientation.hpp"
#include "rotation_pixels.hpp"

namespace netgo::capture {
void DesktopOrientation::reset() noexcept {
    target_.Reset(); staging_.Reset(); processor_.Reset(); enumerator_.Reset();
    videoContext_.Reset(); video_.Reset();
    width_ = height_ = degrees_ = 0;
    std::vector<unsigned char>().swap(pixels_);
}
HRESULT DesktopOrientation::initialize(ID3D11Device* device, ID3D11DeviceContext* context,
                                       const D3D11_TEXTURE2D_DESC& source, unsigned degrees) {
    reset();
    width_ = source.Width; height_ = source.Height; degrees_ = degrees;
    auto desc = source;
    if (degrees != 180) { desc.Width = source.Height; desc.Height = source.Width; }
    desc.Usage = D3D11_USAGE_DEFAULT;
    desc.BindFlags = D3D11_BIND_RENDER_TARGET;
    desc.CPUAccessFlags = desc.MiscFlags = 0;
    auto result = device->CreateTexture2D(&desc, nullptr, &target_);
    if (FAILED(result)) return result;
    // Rotation is optional. Keep a bounded CPU fallback for older GPUs.
    if (FAILED(device->QueryInterface(IID_PPV_ARGS(&video_))) ||
        FAILED(context->QueryInterface(IID_PPV_ARGS(&videoContext_)))) return S_OK;
    D3D11_VIDEO_PROCESSOR_CONTENT_DESC content{};
    content.InputFrameFormat = D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE;
    content.InputWidth = width_; content.InputHeight = height_;
    content.OutputWidth = desc.Width; content.OutputHeight = desc.Height;
    content.Usage = D3D11_VIDEO_USAGE_PLAYBACK_NORMAL;
    if (FAILED(video_->CreateVideoProcessorEnumerator(&content, &enumerator_))) return S_OK;
    D3D11_VIDEO_PROCESSOR_CAPS caps{};
    if (FAILED(enumerator_->GetVideoProcessorCaps(&caps)) ||
        !(caps.FeatureCaps & D3D11_VIDEO_PROCESSOR_FEATURE_CAPS_ROTATION)) return S_OK;
    if (FAILED(video_->CreateVideoProcessor(enumerator_.Get(), 0, &processor_))) return S_OK;
    RECT input{0, 0, LONG(width_), LONG(height_)};
    RECT output{0, 0, LONG(desc.Width), LONG(desc.Height)};
    videoContext_->VideoProcessorSetStreamSourceRect(processor_.Get(), 0, TRUE, &input);
    videoContext_->VideoProcessorSetStreamDestRect(processor_.Get(), 0, TRUE, &output);
    videoContext_->VideoProcessorSetOutputTargetRect(processor_.Get(), TRUE, &output);
    videoContext_->VideoProcessorSetStreamRotation(processor_.Get(), 0, TRUE,
        static_cast<D3D11_VIDEO_PROCESSOR_ROTATION>(degrees / 90));
    return S_OK;
}
HRESULT DesktopOrientation::apply(ID3D11Device* device, ID3D11DeviceContext* context,
                                  ID3D11Texture2D* source, unsigned degrees,
                                  ID3D11Texture2D** output) noexcept {
    *output = source;
    if (!degrees) return S_OK;
    if (degrees != 90 && degrees != 180 && degrees != 270) return E_INVALIDARG;
    try {
        D3D11_TEXTURE2D_DESC desc{};
        source->GetDesc(&desc);
        if (!target_ || width_ != desc.Width || height_ != desc.Height || degrees_ != degrees) {
            auto result = initialize(device, context, desc, degrees);
            if (FAILED(result)) return result;
        }
        if (processor_) {
            D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC in{};
            in.ViewDimension = D3D11_VPIV_DIMENSION_TEXTURE2D;
            D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC out{};
            out.ViewDimension = D3D11_VPOV_DIMENSION_TEXTURE2D;
            ComPtr<ID3D11VideoProcessorInputView> input;
            ComPtr<ID3D11VideoProcessorOutputView> target;
            if (SUCCEEDED(video_->CreateVideoProcessorInputView(source, enumerator_.Get(), &in, &input)) &&
                SUCCEEDED(video_->CreateVideoProcessorOutputView(target_.Get(), enumerator_.Get(), &out, &target))) {
                D3D11_VIDEO_PROCESSOR_STREAM stream{};
                stream.Enable = TRUE; stream.pInputSurface = input.Get();
                if (SUCCEEDED(videoContext_->VideoProcessorBlt(processor_.Get(), target.Get(), 0, 1, &stream))) {
                    *output = target_.Get(); return S_OK;
                }
            }
            processor_.Reset(); // Do not probe a failing driver on every frame.
        }
        if (!staging_) {
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = desc.MiscFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
            auto result = device->CreateTexture2D(&desc, nullptr, &staging_);
            if (FAILED(result)) return result;
        }
        context->CopyResource(staging_.Get(), source);
        D3D11_MAPPED_SUBRESOURCE mapped{};
        auto result = context->Map(staging_.Get(), 0, D3D11_MAP_READ, 0, &mapped);
        if (FAILED(result)) return result;
        try { rotate_bgra(static_cast<const unsigned char*>(mapped.pData), width_, height_,
                          mapped.RowPitch, degrees, pixels_); }
        catch (...) { context->Unmap(staging_.Get(), 0); throw; }
        context->Unmap(staging_.Get(), 0);
        context->UpdateSubresource(target_.Get(), 0, nullptr, pixels_.data(),
                                   (degrees == 180 ? width_ : height_) * 4, 0);
        *output = target_.Get();
        return S_OK;
    } catch (...) { return E_OUTOFMEMORY; }
}
}
