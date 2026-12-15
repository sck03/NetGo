// Explicit interactive test only. Cover the primary display with a numbered
// test pattern. Neither the desktop nor the encoded stream leaves this process.
#define NOMINMAX
#include "gpu_encoder.hpp"
#include "remote_capture_pacing.hpp"
#include <windows.h>
#include <chrono>
#include <exception>
#include <future>
#include <iostream>
#include <stdexcept>
#include <thread>

namespace {
using namespace std::chrono_literals;
using namespace netgo;
using Clock = std::chrono::steady_clock;

struct Pattern {
    HWND window = nullptr;
    Pattern() {
        SetProcessDPIAware();
        if (GetSystemMetrics(SM_CXSCREEN) != 1280 || GetSystemMetrics(SM_CYSCREEN) != 720)
            throw std::runtime_error("requires a 1280x720 test desktop");
        window = CreateWindowExW(WS_EX_TOPMOST | WS_EX_NOACTIVATE, L"STATIC", L"NetGo motion test",
                                 WS_POPUP | WS_VISIBLE, 0, 0, 1280, 720, nullptr, nullptr, nullptr, nullptr);
        if (!window) throw std::runtime_error("test window unavailable");
    }
    ~Pattern() { DestroyWindow(window); }
    void draw(unsigned id) {
        MSG msg;
        while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) DispatchMessageW(&msg);
        auto dc = GetDC(window);
        if (!dc) throw std::runtime_error("test window closed");
        PatBlt(dc, 0, 0, 1280, 720, BLACKNESS);
        PatBlt(dc, (id * 11) % 1100, 120, 180, 480, WHITENESS);
        for (int i = 0; i < 16; ++i)
            if (id & (1u << i)) PatBlt(dc, 80 * i, 0, 80, 80, WHITENESS);
        GdiFlush();
        ReleaseDC(window, dc);
    }
};

struct Probe {
    remote::VideoProfile profile;
    video::MediaRuntime media;
    remote::CapturePacing pacing{profile.fps};
    std::unique_ptr<video::GpuEncoder> encoder;
    video::Codec decoder{media, video::Codec::Mode::decode, 1280, 720, profile.fps};
    std::vector<std::uint8_t> pixels;
    std::exception_ptr failure;
    unsigned timeouts = 0, busy = 0, submitted = 0, packets = 0, decoded = 0, changes = 0, last = 0;
    Clock::time_point start;

    static void submit(void *context, const capture::Surface &s) noexcept {
        auto &p = *static_cast<Probe *>(context);
        try {
            if (s.width != 1280 || s.height != 720) throw std::runtime_error("display changed");
            if (!p.encoder)
                p.encoder = std::make_unique<video::GpuEncoder>(p.media, s, 1280, 720, p.profile.fps, p.profile.bitrate(1280, 720));
            const auto stamp = std::chrono::duration_cast<std::chrono::nanoseconds>(Clock::now() - p.start).count() / 100;
            if (p.encoder->submit(s, stamp)) ++p.submitted;
            else ++p.busy;
        } catch (...) { p.failure = std::current_exception(); }
    }
    void drain() {
        if (!encoder) return;
        for (auto &p : encoder->drain()) {
            ++packets;
            decoder.decode(p.h264.data(), p.h264.size(), p.timestamp, [&](const video::FrameView &frame) {
                video::nv12_to_bgra(frame, pixels);
                unsigned id = 0;
                for (int i = 0; i < 16; ++i)
                    if (pixels.at((40 * 1280 + 80 * i + 40) * 4) > 127) id |= 1u << i;
                if (id && id != last) ++changes;
                last = id;
                ++decoded;
            });
        }
    }
    void run() {
        unsigned sequence = 1;
        std::promise<void> ready;
        auto firstDraw = ready.get_future();
        std::exception_ptr drawingFailure;
        std::jthread painter([&](std::stop_token stop) {
            try {
                Pattern pattern;
                pattern.draw(sequence);
                std::this_thread::sleep_for(150ms);
                ready.set_value();
                while (!stop.stop_requested()) {
                    pattern.draw(++sequence);
                    std::this_thread::sleep_for(8ms);
                }
            } catch (...) {
                drawingFailure = std::current_exception();
                if (sequence == 1) ready.set_exception(drawingFailure);
            }
        });
        firstDraw.get();
        capture::DesktopCapture source;
        using capture::Result;
        if (source.open() != Result::frame) throw std::runtime_error("DXGI unavailable");
        start = Clock::now();
        pacing.start(start);
        while (Clock::now() < start + 10s) {
            drain();
            const auto now = Clock::now();
            if (pacing.due(now) && encoder && !encoder->reserveInput()) ++busy;
            else if (pacing.due(now)) {
                const auto result = source.next(submit, this, 0);
                if (failure) std::rethrow_exception(failure);
                if (result == Result::timeout) ++timeouts;
                else if (result != Result::frame) throw std::runtime_error("DXGI capture failed");
                if (pacing.observe(now, result == Result::frame) && encoder)
                    encoder->setBitrate(pacing.bitrate(profile.bitrate(1280, 720)));
            }
            std::this_thread::sleep_for(8ms);
        }
        painter.request_stop();
        painter.join();
        if (drawingFailure) std::rethrow_exception(drawingFailure);
        while (packets < submitted && Clock::now() < start + 12s) {
            drain();
            std::this_thread::sleep_for(5ms);
        }
        std::cout << "target=" << profile.fps << " draws=" << sequence << " timeouts=" << timeouts
                  << " busy=" << busy << " submitted=" << submitted << " packets=" << packets
                  << " decoded=" << decoded << " changes=" << changes << '\n';
        if (changes < 2 || submitted != packets || packets != decoded)
            throw std::runtime_error("missing motion or incomplete codec output");
    }
};
} // namespace

int main(int argc, char **argv) {
    const std::string_view mode = argc == 2 ? argv[1] : "";
    if (mode != "balanced" && mode != "fast") {
        std::cerr << "Use balanced or fast on an isolated 1280x720 desktop. Covers the screen for 10 seconds.\n";
        return 2;
    }
    try { Probe{remote::profile(mode)}.run(); }
    catch (const std::exception &e) { std::cerr << e.what() << '\n'; return 1; }
}
