#include "gpu_encoder.hpp"
#include "remote_h264.hpp"
#include <windows.h>
#include <psapi.h>
#include <d3d11.h>
#include <wrl/client.h>
#include <charconv>
#include <chrono>
#include <exception>
#include <iostream>
#include <stdexcept>
#include <string_view>
#include <thread>

namespace {
using namespace netgo::video;
using namespace std::chrono_literals;
using Clock = std::chrono::steady_clock;
using netgo::capture::Surface;
constexpr unsigned fps = 20, bitrate = 3'000'000, samples = 30;
constexpr std::int64_t duration = 10'000'000 / fps, requestTime = samples / 2 * duration;

Frame readback(const Surface &surface, Size size) {
    D3D11_TEXTURE2D_DESC desc{};
    surface.texture->GetDesc(&desc);
    desc.BindFlags = desc.MiscFlags = 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    Microsoft::WRL::ComPtr<ID3D11Texture2D> cpu;
    if (FAILED(surface.device->CreateTexture2D(&desc, nullptr, &cpu)))
        throw std::runtime_error("capture staging failed");
    surface.context->CopyResource(cpu.Get(), surface.texture);
    D3D11_MAPPED_SUBRESOURCE map{};
    if (FAILED(surface.context->Map(cpu.Get(), 0, D3D11_MAP_READ, 0, &map)))
        throw std::runtime_error("capture map failed");
    struct Unlock {
        ID3D11DeviceContext *context;
        ID3D11Texture2D *texture;
        ~Unlock() { context->Unmap(texture, 0); }
    } unlock{surface.context, cpu.Get()};
    return bgra_to_nv12(static_cast<const std::uint8_t *>(map.pData), surface.width, surface.height,
                        map.RowPitch, size.width, size.height);
}

// Check output timestamps, not the iteration that drained a possibly delayed sample.
// The second decoder has never seen the original SPS, PPS or reference pictures.
struct Verification {
    MediaRuntime &media;
    Size size;
    Codec decoder{media, Codec::Mode::decode, size.width, size.height, fps};
    std::unique_ptr<Codec> fresh;
    std::vector<std::uint8_t> bgra;
    unsigned packets = 0, frames = 0, before = 0, after = 0, recovered = 0;
    std::size_t bytes = 0;
    bool supported = false;

    void consume(const std::vector<Packet> &output) {
        for (const auto &packet : output) {
            ++packets;
            bytes += packet.h264.size();
            if (netgo::remote::restart_frame(packet.h264)) {
                if (packet.timestamp < requestTime) ++before;
                else if (++after == 1) fresh = std::make_unique<Codec>(media, Codec::Mode::decode, size.width, size.height, fps);
            }
            auto validate = [&](const FrameView &frame) {
                nv12_to_bgra(frame, bgra);
                if (bgra.size() != std::size_t(size.width) * size.height * 4)
                    throw std::runtime_error("invalid decoded frame");
            };
            decoder.decode(packet.h264.data(), packet.h264.size(), packet.timestamp,
                           [&](const FrameView &frame) { validate(frame); ++frames; });
            // Allow decoder latency, but never let a later IDR mask a failed restart.
            if (fresh && after == 1 && !recovered)
                fresh->decode(packet.h264.data(), packet.h264.size(), packet.timestamp,
                              [&](const FrameView &frame) { validate(frame); ++recovered; });
        }
    }

    void report(std::string_view source, Clock::time_point start) const {
        if (packets < 20 || frames < 20) throw std::runtime_error("codec produced too few frames");
        if (!before) throw std::runtime_error("missing initial SPS/PPS/IDR");
        if (supported && !after) throw std::runtime_error("request accepted but no subsequent SPS/PPS/IDR");
        if (after && !recovered) throw std::runtime_error("fresh decoder did not recover");
        std::cout << "PASS " << source << " width=" << size.width << " height=" << size.height
                  << " packets=" << packets << " frames=" << frames << " idr_before=" << before
                  << " idr_after=" << after << " fresh_decode=" << recovered
                  << " keyframe_request=" << (supported ? "accepted" : "unsupported")
                  << " encoded_bytes=" << bytes << " elapsed_ms="
                  << std::chrono::duration_cast<std::chrono::milliseconds>(Clock::now() - start).count()
                  << " (one repeated image, no transport or display measurement)\n";
    }
};

void software(MediaRuntime &media, const Frame &frame, std::string_view source) {
    Codec encoder(media, Codec::Mode::encode, frame.width, frame.height, fps, bitrate);
    Verification check{media, {frame.width, frame.height}};
    const auto start = Clock::now();
    for (unsigned i = 0; i < samples; ++i) {
        if (i == samples / 2) check.supported = encoder.requestKeyframe();
        check.consume(encoder.encode(frame, i * duration));
    }
    check.report(source, start);
}

void synthetic(MediaRuntime &media, unsigned cycles) {
    Frame frame{1280, 720, std::vector<std::uint8_t>(1280 * 720 * 3 / 2, 128)};
    for (unsigned i = 0; i < 1280 * 720; ++i) frame.nv12[i] = std::uint8_t(16 + i % 220);
    for (unsigned i = 1; i <= cycles; ++i) {
        software(media, frame, "synthetic software");
        // Sample after the encoder, both decoders and the converted frames leave scope.
        PROCESS_MEMORY_COUNTERS_EX memory{};
        DWORD handles = 0;
        if (!GetProcessMemoryInfo(GetCurrentProcess(), reinterpret_cast<PROCESS_MEMORY_COUNTERS *>(&memory), sizeof(memory)) ||
            !GetProcessHandleCount(GetCurrentProcess(), &handles))
            throw std::runtime_error("process counters unavailable");
        std::cout << "released cycle=" << i << " handles=" << handles << " private_bytes=" << memory.PrivateUsage
                  << " working_set=" << memory.WorkingSetSize << '\n';
    }
}

void hardware(MediaRuntime &media, const Surface &surface, Size size) {
    GpuEncoder encoder(media, surface, size.width, size.height, fps, bitrate);
    Verification check{media, size};
    const auto start = Clock::now();
    for (unsigned i = 0; i < samples; ++i) {
        std::this_thread::sleep_until(start + i * (1000ms / fps));
        check.consume(encoder.drain());
        while (!encoder.reserveInput()) {
            if (Clock::now() >= start + 3s) throw std::runtime_error("GPU input stalled");
            std::this_thread::sleep_for(5ms);
            check.consume(encoder.drain());
        }
        if (i == samples / 2) check.supported = encoder.requestKeyframe();
        if (!encoder.submit(surface, i * duration)) throw std::runtime_error("GPU input busy");
    }
    while (check.packets < samples && Clock::now() < start + 3s) {
        check.consume(encoder.drain());
        std::this_thread::sleep_for(5ms);
    }
    check.report("DXGI hardware", start);
}

struct Capture {
    MediaRuntime &media;
    bool gpu;
    std::exception_ptr error;
    static void run(void *context, const Surface &surface) noexcept {
        auto &self = *static_cast<Capture *>(context);
        try {
            if (surface.clockwise_rotation) throw std::runtime_error("capture orientation was not normalized");
            auto size = fit_size(surface.width, surface.height);
            if (self.gpu) hardware(self.media, surface, size);
            else software(self.media, readback(surface, size), "DXGI software");
        } catch (...) { self.error = std::current_exception(); }
    }
};
} // namespace

int main(int argc, char **argv) {
    const std::string_view mode = argc >= 2 ? argv[1] : "";
    try {
        MediaRuntime media;
        if (mode == "--check" && argc <= 3) {
            unsigned cycles = 1;
            if (argc == 3) {
                const std::string_view text = argv[2];
                const auto end = text.data() + text.size();
                const auto parsed = std::from_chars(text.data(), end, cycles);
                if (parsed.ec != std::errc{} || parsed.ptr != end || cycles == 0 || cycles > 1000) {
                    std::cerr << "expected 1 to 1000 cycles\n";
                    return 2;
                }
            }
            synthetic(media, cycles);
            return 0;
        }
        if (argc != 2 || (mode != "--run" && mode != "--gpu")) {
            std::cerr << "--check [cycles] synthetic | --run desktop software | --gpu desktop hardware only, no images saved\n";
            return 2;
        }
        using netgo::capture::Result;
        netgo::capture::DesktopCapture capture;
        if (capture.open() != Result::frame) throw std::runtime_error("interactive desktop unavailable");
        Capture source{media, mode == "--gpu"};
        const auto until = Clock::now() + 5s;
        while (Clock::now() < until) {
            const auto result = capture.next(Capture::run, &source, 16);
            if (source.error) std::rethrow_exception(source.error);
            if (result == Result::frame) return 0;
            if (result != Result::timeout) break;
        }
        throw std::runtime_error("no desktop frame");
    } catch (const std::exception &e) {
        std::cerr << "FAIL " << mode << " " << e.what() << '\n';
        return 1;
    }
}
