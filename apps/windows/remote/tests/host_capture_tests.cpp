#include "host_capture.hpp"
#include "remote_h264.hpp"
#include <iostream>
#include <stdexcept>
#include <thread>

namespace {
void check(bool value, const char *message) { if (!value) throw std::runtime_error(message); }
}
int main() try {
    using namespace netgo;
    using Microsoft::WRL::ComPtr;
    video::MediaRuntime media;
    ComPtr<ID3D11Device> device;
    ComPtr<ID3D11DeviceContext> context;
    check(SUCCEEDED(D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_WARP, nullptr,
        D3D11_CREATE_DEVICE_BGRA_SUPPORT, nullptr, 0, D3D11_SDK_VERSION, &device, nullptr, &context)), "WARP device");
    std::vector<uint32_t> pixels(64 * 64, 0xff3377aa);
    D3D11_TEXTURE2D_DESC d{};
    d.Width = d.Height = 64; d.MipLevels = d.ArraySize = d.SampleDesc.Count = 1;
    d.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    D3D11_SUBRESOURCE_DATA initial{pixels.data(), 64 * 4, 0};
    ComPtr<ID3D11Texture2D> texture;
    check(SUCCEEDED(device->CreateTexture2D(&d, &initial, &texture)), "synthetic texture");
    desktop::HostCapture stream(media, remote::profile("balanced"), desktop::HostCapture::EncoderPreference::software);
    bool live = true;
    stream.allowed = [&] { return live; }; stream.status = [](std::string) {};
    capture::Surface surface{device.Get(), context.Get(), texture.Get(), 64, 64, 0, 0, 0, 0, false};
    for (unsigned i = 0; i < 4; ++i) desktop::HostCapture::read(&stream, surface);
    check(stream.error.empty() && stream.frame.nv12.size() == 64 * 64 * 3 / 2, "compact retained picture");
    stream.packets.clear();
    bool recovered = false;
    video::Codec fresh(media, video::Codec::Mode::decode, 64, 64, 30);
    for (unsigned i = 0; i < 8 && !recovered; ++i) {
        stream.keyframeRequested = true;
        check(stream.repeat(), "static desktop waited for new capture");
        for (const auto &packet : stream.packets) if (remote::restart_frame(packet.body)) {
            fresh.decode(packet.body.data(), packet.body.size(), i * 333333,
                [&](const video::FrameView &frame) { check(frame.width == 64 && frame.height == 64, "recovery size"); recovered = true; });
        }
        stream.packets.clear();
        std::this_thread::sleep_for(std::chrono::milliseconds(1));
    }
    check(recovered, "fresh decoder did not recover from static picture");
    live = false; stream.keyframeRequested = true;
    bool rejected = false;
    try { stream.repeat(); } catch (const std::exception &) { rejected = true; }
    check(rejected, "cancelled capture encoded another recovery frame");
    std::cout << "PASS compact static recovery, fresh decoder and cancellation\n";
} catch (const std::exception &error) { std::cerr << error.what() << '\n'; return 1; }
