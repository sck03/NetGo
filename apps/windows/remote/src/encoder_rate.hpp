#pragma once
#include <strmif.h>
#include <codecapi.h>

namespace netgo::video {
// A driver may refuse a live update. Preserve the stream and the new raw
// capture cadence even when it can only use the initial MF media type.
inline bool changeBitrate(IMFTransform *encoder, unsigned bitrate) {
    Microsoft::WRL::ComPtr<ICodecAPI> control;
    if (FAILED(encoder->QueryInterface(IID_ICodecAPI, reinterpret_cast<void **>(control.GetAddressOf())))) return false;
    VARIANT value{};
    value.vt = VT_UI4;
    value.ulVal = bitrate;
    constexpr GUID key{STATIC_CODECAPI_AVEncCommonMeanBitRate};
    return SUCCEEDED(control->SetValue(&key, &value));
}
}
