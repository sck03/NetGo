#pragma once
#include <d3d11.h>
#include <wrl/client.h>
#include <vector>

namespace netgo::capture {
// One instance per capture. Ordinary landscape capture stays zero-copy.
class DesktopOrientation {
    template<class T> using ComPtr = Microsoft::WRL::ComPtr<T>;
    ComPtr<ID3D11Texture2D> target_, staging_;
    ComPtr<ID3D11VideoDevice> video_;
    ComPtr<ID3D11VideoContext> videoContext_;
    ComPtr<ID3D11VideoProcessorEnumerator> enumerator_;
    ComPtr<ID3D11VideoProcessor> processor_;
    unsigned width_{}, height_{}, degrees_{};
    std::vector<unsigned char> pixels_;
    HRESULT initialize(ID3D11Device*, ID3D11DeviceContext*, const D3D11_TEXTURE2D_DESC&, unsigned);
public:
    void reset() noexcept;
    HRESULT apply(ID3D11Device*, ID3D11DeviceContext*, ID3D11Texture2D*, unsigned,
                  ID3D11Texture2D**) noexcept;
};
}
