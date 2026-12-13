#pragma once
#include <mftransform.h>
#include <strmif.h>
#include <codecapi.h>
#include <wrl/client.h>

namespace netgo::video {
// Both MF encoders can reject live controls. Preserve the stream on failure.
inline bool setEncoderValue(IMFTransform *encoder, const GUID &key, unsigned number) noexcept {
    Microsoft::WRL::ComPtr<ICodecAPI> control;
    if (!encoder || FAILED(encoder->QueryInterface(IID_ICodecAPI, reinterpret_cast<void **>(control.GetAddressOf())))) return false;
    VARIANT value{};
    value.vt = VT_UI4;
    value.ulVal = number;
    return SUCCEEDED(control->SetValue(&key, &value));
}
inline bool changeBitrate(IMFTransform *encoder, unsigned bitrate) noexcept {
    constexpr GUID key{STATIC_CODECAPI_AVEncCommonMeanBitRate};
    return setEncoderValue(encoder, key, bitrate);
}
inline bool forceKeyframe(IMFTransform *encoder) noexcept {
    return setEncoderValue(encoder, CODECAPI_AVEncVideoForceKeyFrame, 1);
}
}
