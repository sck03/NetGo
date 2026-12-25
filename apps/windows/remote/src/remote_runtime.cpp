#include "remote_control_reply.hpp"
#include "remote_inventory.hpp"
#include "remote_runtime.hpp"
#include "remote_status.hpp"
#include "remote_capture_pacing.hpp"
#include "ui_preferences.hpp"
#include "direct_device.hpp"
#include "connection.hpp"
#include "remote_transport.hpp"
#include "remote_input.hpp"
#include "netgo_remote_client.h"
#include "desktop_capture.hpp"
#include "video_codec.hpp"
#include "gpu_encoder.hpp"
#include "netgo_remote_host.h"
#include "remote_files.hpp"
#include <deque>
#include <cstring>
#include "audio.hpp"
#include <openssl/evp.h>
#include <d3d11.h>
#include <wrl/client.h>
#include "host_input.hpp"
#include <mutex>
#include <algorithm>
#include <atomic>
#include <utility>

namespace netgo::desktop {
namespace {
Json call(const std::string &site, const std::string &method, const std::string &path,
          const Json &body = nullptr, const std::string &idem = {},
          const std::function<bool()> &active = {}) {
    return pipeCall({{"action", "remote-call"},
                     {"site", site},
                     {"method", method},
                     {"path", path},
                     {"body", body},
                     {"idempotency", idem}},
                    active);
}
using netgo::remote::control_error;
Json context(const std::string &site, const std::function<bool()> &active = {}) {
    return pipeCall({{"action", "remote-context"}, {"site", site}}, active);
}

struct Capture {
    Capture(video::MediaRuntime &runtime, bool direct) : media(runtime),
        quality(remote::selectedProfile(direct ? DirectDevice::quality() : remote::qualityIndex(UiPreferences::load().remoteQuality))) {}
    video::MediaRuntime &media;
    Microsoft::WRL::ComPtr<ID3D11Texture2D> texture;
    video::Frame frame;
    HostInput input;
    std::unique_ptr<video::GpuEncoder> gpu;
    std::unique_ptr<video::Codec> software;
    bool selected = false;
    std::atomic_bool keyframeRequested{false};
    const remote::VideoProfile quality;
    remote::CapturePacing pacing{quality.fps};
    unsigned sourceWidth = 0, sourceHeight = 0;
    void resetEncoder() {
        input.release();
        texture.Reset(); gpu.reset(); software.reset(); selected = false;
        packets.clear(); error.clear();
    }
    std::deque<remote::Message> packets;
    void enqueue(std::vector<video::Packet> output) {
        for (auto &p : output) {
            if (packets.size() >= 8) throw Error("remote_encoder_backpressure");
            packets.push_back({remote::Kind::video, std::move(p.h264)});
        }
    }
    std::string error;
    std::function<bool()> allowed;
    std::function<void(std::string)> status;
    Clock::time_point started = Clock::now();
    static void read(void *ctx, const capture::Surface &s) noexcept {
        auto &c = *static_cast<Capture *>(ctx);
        try {
            if (!c.allowed())
                throw Error("remote_closed");
            // DXGI masks protected pixels; the rest of the desktop remains shareable.
            // Keep the negotiated stream dimensions. Rebuild capture/encoding
            // when the source mode changes, without changing ticket ownership.
            if (c.sourceWidth != s.width || c.sourceHeight != s.height) c.resetEncoder();
            c.sourceWidth = s.width; c.sourceHeight = s.height;
            auto size = video::fit_size(s.width, s.height);
            if (c.frame.width) { size.width = c.frame.width; size.height = c.frame.height; }
            c.frame.width = size.width;
            c.frame.height = size.height;
            if (!c.selected) {
                const auto fps = c.quality.fps;
                const auto bitrate = c.pacing.bitrate(c.quality.bitrate(size.width, size.height));
                c.selected = true;
                try {
                    c.gpu = std::make_unique<video::GpuEncoder>(c.media, s, size.width, size.height, fps, bitrate);
                    c.status("编码：GPU 直接硬件 H.264");
                } catch (...) {
                    c.software = std::make_unique<video::Codec>(c.media, video::Codec::Mode::encode, size.width,
                                                                size.height, fps, bitrate);
                    c.status("硬件编码不可用，使用软件 H.264");
                }
            }
            auto stamp =
                std::chrono::duration_cast<std::chrono::nanoseconds>(Clock::now() - c.started).count() / 100;
            if (c.keyframeRequested.exchange(false, std::memory_order_acq_rel)) {
                if (c.gpu) (void)c.gpu->requestKeyframe();
                else if (c.software) (void)c.software->requestKeyframe();
            }
            if (c.gpu) {
                if (!c.gpu->submit(s, stamp)) throw Error("remote_encoder_backpressure");
            } else {
                D3D11_TEXTURE2D_DESC desc{};
                s.texture->GetDesc(&desc);
                if (!c.texture) {
                    desc.BindFlags = 0;
                    desc.MiscFlags = 0;
                    desc.Usage = D3D11_USAGE_STAGING;
                    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
                    if (FAILED(s.device->CreateTexture2D(&desc, nullptr, c.texture.GetAddressOf())))
                        throw Error("remote_capture_failed");
                }
                s.context->CopyResource(c.texture.Get(), s.texture);
                D3D11_MAPPED_SUBRESOURCE map{};
                if (FAILED(s.context->Map(c.texture.Get(), 0, D3D11_MAP_READ, 0, &map)))
                    throw Error("remote_capture_failed");
                try {
                    video::bgra_to_nv12(static_cast<const unsigned char *>(map.pData), s.width, s.height,
                                        map.RowPitch, size.width, size.height, c.frame);
                } catch (...) {
                    s.context->Unmap(c.texture.Get(), 0);
                    throw;
                }
                s.context->Unmap(c.texture.Get(), 0);
                c.enqueue(c.software->encode(c.frame, stamp));
            }
            c.input.left = s.desktop_left;
            c.input.top = s.desktop_top;
            c.input.screenWidth = s.width;
            c.input.screenHeight = s.height;
        } catch (const std::exception &e) {
            c.error = e.what();
        }
    }
};
} // namespace

Json inventory(const std::string &site, const std::string &after, const std::function<bool()> &active) {
    return remote::inventoryPage([&](const std::string& path){return call(site, "GET", path, nullptr, {}, active);}, after);
}

std::string clipboardText(const std::optional<std::string> &value) {
    HWND owner = CreateWindowExW(0, L"STATIC", L"NetGo clipboard", 0, 0, 0, 0, 0, HWND_MESSAGE, nullptr,
                                 nullptr, nullptr);
    if (!owner)
        throw Error("remote_clipboard_unavailable");
    if (!OpenClipboard(owner)) {
        DestroyWindow(owner);
        throw Error("remote_clipboard_busy");
    }
    try {
        std::string text;
        if (value) {
            if (value->size() > 8192 || value->find('\0') != std::string::npos)
                throw Error("remote_clipboard_too_large");
            auto wideText = wide(*value);
            auto memory = GlobalAlloc(GMEM_MOVEABLE, (wideText.size() + 1) * sizeof(wchar_t));
            if (!memory)
                throw Error("remote_clipboard_unavailable");
            auto data = GlobalLock(memory);
            if (!data) {
                GlobalFree(memory);
                throw Error("remote_clipboard_unavailable");
            }
            std::memcpy(data, wideText.c_str(), (wideText.size() + 1) * sizeof(wchar_t));
            GlobalUnlock(memory);
            if (!EmptyClipboard() || !SetClipboardData(CF_UNICODETEXT, memory)) {
                GlobalFree(memory);
                throw Error("remote_clipboard_unavailable");
            }
        } else if (IsClipboardFormatAvailable(CF_UNICODETEXT)) {
            auto memory = GetClipboardData(CF_UNICODETEXT);
            auto size = GlobalSize(memory);
            if (size > 32768)
                throw Error("remote_clipboard_too_large");
            auto data = static_cast<const wchar_t *>(GlobalLock(memory));
            if (!data)
                throw Error("remote_clipboard_unavailable");
            auto count = wcsnlen(data, size / sizeof(wchar_t));
            try {
                if (count == size / sizeof(wchar_t))
                    throw Error("remote_clipboard_invalid");
                text = utf8(std::wstring(data, count));
            } catch (...) {
                GlobalUnlock(memory);
                throw;
            }
            GlobalUnlock(memory);
            if (text.size() > 8192)
                throw Error("remote_clipboard_too_large");
        }
        CloseClipboard();
        DestroyWindow(owner);
        return text;
    } catch (...) {
        CloseClipboard();
        DestroyWindow(owner);
        throw;
    }
}
void host(video::MediaRuntime &media, const std::string &site, HostCallbacks cb) {
    struct Host {
        video::MediaRuntime &media;
        std::string site;
        HostCallbacks cb;
        std::unique_ptr<capture::DesktopCapture> source{};
        std::wstring display{};
        std::unique_ptr<Capture> capture{};
        std::unique_ptr<audio::Stream> audio{};
        Clock::time_point captureLost{};
        bool captureReady = true;
        bool audioUnavailable = false;
    };
    Host h{media, site, std::move(cb)};
    auto exchange = dataRoot() / (h.cb.direct ? L"DirectExchange" : L"Exchange");
    secureDirectory(exchange);
    auto folder = remote::path_text(exchange);
    wchar_t machine[128]{};
    DWORD count = 128;
    GetComputerNameW(machine, &count);
    auto name = utf8(machine);
    ng_remote_host_options o{};
    o.struct_size = sizeof(o);
    o.abi_version = NG_REMOTE_HOST_ABI;
    o.site_id = site.c_str();
    o.name = name.c_str();
    o.platform = "windows";
    o.exchange_directory = folder.c_str();
    o.capabilities =
        NG_REMOTE_VIEW | NG_REMOTE_INPUT | NG_REMOTE_CLIPBOARD | NG_REMOTE_UPLOAD | NG_REMOTE_DOWNLOAD;
    try {
        audio::Stream probe(true);
        o.capabilities |= NG_REMOTE_AUDIO;
    } catch (...) {
    }
    o.unattended = h.cb.unattended;
    o.context = &h;
    o.active = [](void *p) -> int32_t { return static_cast<Host *>(p)->cb.running(); };
    o.control = [](void *p, const char *method, const char *path, const char *body, const char *idem,
                   char *output, size_t capacity, size_t *length) -> int32_t {
        try {
            auto &h = *static_cast<Host *>(p);
            auto active = h.cb.running;
            if (auto budget = ng_remote_control_cleanup_timeout(method, path, body)) {
                auto end = Clock::now() + std::chrono::milliseconds(budget);
                active = [end] { return Clock::now() < end; };
            }
            const bool isContext = std::string(method) == "CONTEXT";
            auto value = h.cb.control
                ? h.cb.control({{"action", isContext ? "remote-context" : "remote-call"},
                                {"site", h.site}, {"method", method}, {"path", path},
                                {"body", *body ? Json::parse(body) : Json()}, {"idempotency", idem}}, active)
                : isContext ? context(h.site, active)
                            : call(h.site, method, path, *body ? Json::parse(body) : Json(), idem, active);
            if (value.is_object() && value.size() == 1 && value.contains("error"))
                throw Error(value.at("error").get<std::string>());
            auto text = value.dump();
            if (text.size() > capacity)
                return -1;
            std::copy(text.begin(), text.end(), output);
            *length = text.size();
            return 0;
        } catch (const std::exception& error) {
            return control_error(error, output, capacity, length);
        }
    };
    o.consent = [](void *p, const char *user, uint32_t caps, int64_t *expires) -> int32_t {
        return static_cast<Host *>(p)->cb.consent(user, caps, expires) == caps;
    };
    o.open = [](void *p, uint32_t caps, uint32_t *w, uint32_t *height, uint32_t *rate) -> int32_t {
        try {
            auto &h = *static_cast<Host *>(p);
            h.capture = std::make_unique<Capture>(h.media, h.cb.direct != nullptr);
            h.capture->allowed = h.cb.running;
            h.capture->status = h.cb.status;
            h.source = std::make_unique<capture::DesktopCapture>();
            h.captureLost = {};
            h.captureReady = true;
            h.audioUnavailable = false;
            if (h.source->open() != capture::Result::frame)
                return -1;
            h.display = h.source->display_name();
            auto end = Clock::now() + std::chrono::seconds(3);
            while (!h.capture->frame.width && h.cb.running() && Clock::now() < end) {
                const auto result = h.source->next(Capture::read, h.capture.get(), 16);
                if (result != capture::Result::frame && result != capture::Result::timeout)
                    throw Error("remote_capture_failed");
                if (!h.capture->error.empty())
                    throw Error(h.capture->error);
            }
            if (!h.capture->frame.width)
                return -1;
            if (caps & NG_REMOTE_AUDIO) {
                try { h.audio = std::make_unique<audio::Stream>(true); }
                catch (...) { h.audio.reset(); h.audioUnavailable = true; }
            }
            *w = h.capture->frame.width;
            *height = h.capture->frame.height;
            *rate = h.capture->quality.fps;
            h.capture->pacing.start(Clock::now());
            return 0;
        } catch (const std::exception &e) {
            static_cast<Host *>(p)->cb.status(e.what());
            return -1;
        }
    };
    o.poll = [](void *p, uint32_t *kind, uint8_t *output, size_t capacity, size_t *length) -> int32_t {
        try {
            auto &h = *static_cast<Host *>(p);
            *length = 0;
            if (h.capture->packets.empty()) {
                auto &stream = *h.capture;
                if (stream.gpu && h.captureReady) stream.enqueue(stream.gpu->drain());
                auto now = Clock::now();
                if (h.captureLost != Clock::time_point{} && now - h.captureLost > std::chrono::seconds(3))
                    throw Error("remote_capture_lost");
                if (stream.pacing.due(now) && (!h.captureReady || !stream.gpu || stream.gpu->reserveInput())) {
                    if (!h.captureReady) {
                        if (h.source->open(h.display) != capture::Result::frame) {
                            stream.pacing.start(Clock::now() + std::chrono::milliseconds(250));
                            return 0;
                        }
                        stream.resetEncoder();
                        now = Clock::now();
                        stream.pacing.start(now);
                        h.captureReady = true;
                    }
                    auto r = h.source->next(Capture::read, &stream, 0);
                    if (r != capture::Result::frame && r != capture::Result::timeout) {
                        h.capture->input.release();
                        if (h.captureLost == Clock::time_point{}) h.captureLost = Clock::now();
                        h.captureReady = false;
                        stream.pacing.start(Clock::now() + std::chrono::milliseconds(250));
                        h.cb.status("显示设备变化，正在恢复画面…");
                        return 0;
                    }
                    if (r == capture::Result::frame) h.captureLost = {};
                    if (!h.capture->error.empty())
                        throw Error(h.capture->error);
                    if (stream.pacing.observe(now, r == capture::Result::frame)) {
                        const auto rate = stream.pacing.bitrate(stream.quality.bitrate(stream.frame.width, stream.frame.height));
                        if (stream.gpu) stream.gpu->setBitrate(rate);
                        else if (stream.software) stream.software->setBitrate(rate);
                    }
                }
                if (h.audio) {
                    try {
                    for (auto &packet : h.audio->capture()) {
                        if (h.capture->packets.size() >= 8)
                            throw Error("remote_audio_backpressure");
                        h.capture->packets.push_back({remote::Kind::audio, std::move(packet)});
                    }
                    } catch (...) {
                        h.audio.reset();
                        h.audioUnavailable = true;
                        h.cb.status("音频设备不可用，继续共享画面");
                    }
                }
            }
            if (!h.capture->packets.empty()) {
                auto &m = h.capture->packets.front();
                if (m.body.size() > capacity)
                    return -1;
                std::copy(m.body.begin(), m.body.end(), output);
                *length = m.body.size();
                *kind = uint32_t(m.kind);
                h.capture->packets.pop_front();
            }
            return 0;
        } catch (...) {
            return -1;
        }
    };
    o.input = [](void *p, const char *json, size_t size, int32_t (*active)(void *), void *activity) -> int32_t {
        try {
            auto& h = *static_cast<Host *>(p);
            auto event = Json::parse(json, json + size);
            if (h.captureLost != Clock::time_point{} && event.at("type") != "release") return NG_REMOTE_INPUT_INTERRUPTED;
            if (event.at("type") != "release" && !active(activity)) return NG_REMOTE_INPUT_INTERRUPTED;
            h.capture->input.apply(event);
            return 0;
        } catch (...) {
            return -1;
        }
    };
    o.request_keyframe = [](void *p) -> int32_t {
        auto &h = *static_cast<Host *>(p);
        if (!h.capture) return -1;
        h.capture->keyframeRequested.store(true, std::memory_order_release);
        return 0;
    };
    o.close = [](void *p) {
        auto &h = *static_cast<Host *>(p);
        h.audio.reset();
        h.capture.reset();
        h.source.reset();
    };
    o.clipboard = [](void *, int32_t set, const char *text, size_t size, char *output, size_t capacity,
                     size_t *length, int32_t (*active)(void *), void *activity) -> int32_t {
        try {
            if (!active(activity)) return -1;
            auto value =
                clipboardText(set ? std::optional<std::string>(std::string(text, size)) : std::nullopt);
            if (!active(activity) || value.size() > capacity)
                return -1;
            std::copy(value.begin(), value.end(), output);
            *length = value.size();
            return 0;
        } catch (...) {
            return -1;
        }
    };
    o.status = [](void *p, const char *code) {
        auto &h = *static_cast<Host *>(p);
        std::string text = code;
        if (text == "remote_host_waiting")
            text = h.cb.direct ? "直连共享已开启；仅已授权设备可免确认，停止共享可立即断开"
                               : "共享已开启；每次连接需要本机确认";
        else if (text == "remote_host_unattended")
            text = "后台共享已开启；仅接受站点授权账号，停止后台共享或退出 NetGo 可撤销";
        else if (text == "remote_host_connected")
            text = std::string(h.audioUnavailable ? "音频设备不可用，继续共享画面；文件交换目录："
                                                 : "正在共享桌面；文件交换目录：") +
                   remote::path_text(dataRoot() / (h.cb.direct ? L"DirectExchange" : L"Exchange"));
        else if (text == "remote_host_stopped")
            text = "桌面共享已停止";
        h.cb.status(netgo::remote::accessMessage(text));
    };
    ng_remote_host *raw = nullptr;
    const auto selectAccess = [](void *p, const char *peer, uint32_t offered, int64_t *expires) -> uint32_t {
        return static_cast<Host *>(p)->cb.consent(peer, offered, expires);
    };
    const auto result = h.cb.direct
        ? ng_direct_host_create_selective(&o, h.cb.direct, h.cb.bindAddress.c_str(), NG_DIRECT_PORT, selectAccess, &raw)
        : ng_remote_host_create(&o, &raw);
    if (result != 0)
        throw Error(netgo::remote::accessMessage("remote_host_failed"));
    std::unique_ptr<ng_remote_host, decltype(&ng_remote_host_destroy)> host(raw, ng_remote_host_destroy);
    ng_remote_host_run(host.get());
}

void view(video::MediaRuntime &media, const std::string &site, const std::string &hostID, uint32_t capabilities, ViewerCallbacks cb) {
    struct Bridge {
        video::MediaRuntime &media;
        std::string site;
        ViewerCallbacks cb;
        ng_remote_client *client = nullptr;
        std::unique_ptr<video::Codec> decoder;
        std::unique_ptr<audio::Stream> sound;
        uint32_t capabilities = 0;
        std::array<std::shared_ptr<Frame>, 3> frames{};
        // The decoder and tick callbacks share one client loop. Keep only the
        // latest compact picture while hidden, even if the stream goes idle.
        video::Frame pending{};

        bool visible() const { return !cb.displayActive || cb.displayActive(); }
        bool present(const video::FrameView& decoded) {
            for (auto& frame : frames) {
                if (!frame) frame = std::make_shared<Frame>();
                if (frame.use_count() != 1) continue;
                frame->width = decoded.width;
                frame->height = decoded.height;
                video::nv12_to_bgra(decoded, frame->bgra);
                cb.present(frame);
                return true;
            }
            return false;
        }
    };
    Bridge bridge{media, site, std::move(cb), nullptr, {}, {}};
    ng_remote_client_options options{};
    options.struct_size = sizeof(options);
    options.abi_version = NG_REMOTE_CLIENT_ABI;
    options.site_id = site.c_str();
    options.host_id = hostID.c_str();
    options.capabilities = capabilities;
    options.context = &bridge;
    options.active = [](void *p) -> int32_t { return static_cast<Bridge *>(p)->cb.running() ? 1 : 0; };
    options.control = [](void *p, const char *method, const char *path, const char *body, const char *idem,
                         char *output, size_t capacity, size_t *length) -> int32_t {
        try {
            auto &b = *static_cast<Bridge *>(p);
            auto active = b.cb.running;
            // Cancelling the viewer must still close its issued/active server session.
            // This borrows the existing VPN identity with a separate cleanup deadline.
            if (auto budget = ng_remote_control_cleanup_timeout(method, path, body)) {
                auto end = Clock::now() + std::chrono::milliseconds(budget);
                active = [end] { return Clock::now() < end; };
            }
            auto value = std::string(method) == "CONTEXT"
                             ? context(b.site, active)
                             : call(b.site, method, path, *body ? Json::parse(body) : Json(), idem, active);
            auto text = value.dump();
            if (text.size() > capacity)
                return -1;
            std::copy(text.begin(), text.end(), output);
            *length = text.size();
            return 0;
        } catch (const std::exception& error) {
            return control_error(error, output, capacity, length);
        }
    };
    options.sign = [](void *p, const uint8_t *bytes, size_t size, uint8_t output[64]) -> int32_t {
        try {
            auto &b = *static_cast<Bridge *>(p);
            auto ctx = context(b.site, b.cb.running);
            auto seed = credentialRead("device/" + ctx.at("credential_scope").get<std::string>());
            if (seed.size() != 32 || publicKey(seed) != ctx.at("public_key").get<std::string>()) {
                wipe(seed);
                return -1;
            }
            auto privateKey = std::unique_ptr<EVP_PKEY, decltype(&EVP_PKEY_free)>(
                EVP_PKEY_new_raw_private_key(EVP_PKEY_ED25519, nullptr,
                                             reinterpret_cast<const uint8_t *>(seed.data()), seed.size()),
                EVP_PKEY_free);
            wipe(seed);
            auto signer =
                std::unique_ptr<EVP_MD_CTX, decltype(&EVP_MD_CTX_free)>(EVP_MD_CTX_new(), EVP_MD_CTX_free);
            size_t n = 64;
            return privateKey && signer &&
                           EVP_DigestSignInit(signer.get(), nullptr, nullptr, nullptr, privateKey.get()) ==
                               1 &&
                           EVP_DigestSign(signer.get(), output, &n, bytes, size) == 1 && n == 64
                       ? 0
                       : -1;
        } catch (...) {
            return -1;
        }
    };
    options.event = [](void *p, const char *text) {
        try {
            auto &b = *static_cast<Bridge *>(p);
            if (b.cb.event)
                b.cb.event(Json::parse(text));
        } catch (...) {
        }
    };
    options.tick = [](void *p) {
        try {
            auto &b = *static_cast<Bridge *>(p);
            if (!b.pending.nv12.empty() && b.visible() && b.present(video::frame_view(b.pending)))
                b.pending = {};
            if (b.cb.commands)
                for (const auto &command : b.cb.commands()) {
                    auto s = command.dump();
                    if (ng_remote_client_command(b.client, s.data(), s.size()) != 0 && b.cb.event)
                        b.cb.event({{"error", "remote_command_busy"}});
                }
        } catch (...) {
        }
    };
    options.input = [](void *p, char *output, size_t capacity, size_t *length) -> int32_t {
        return static_cast<Bridge *>(p)->cb.inputs(output, capacity, length);
    };
    options.format = [](void *p, uint32_t w, uint32_t h, uint32_t rate, uint32_t caps) -> int32_t {
        try {
            auto &b = *static_cast<Bridge *>(p);
            b.decoder = std::make_unique<video::Codec>(b.media, video::Codec::Mode::decode, w, h, rate);
            b.pending = {};
            b.capabilities = caps;
            if (caps & NG_REMOTE_AUDIO) {
                try { b.sound = std::make_unique<audio::Stream>(false); }
                catch (...) { b.sound.reset(); }
            }
            if (b.cb.permissions)
                b.cb.permissions(caps);
            return 0;
        } catch (...) {
            return -1;
        }
    };
    options.audio = [](void *p, const uint8_t *bytes, size_t size) -> int32_t {
        try {
            auto& b = *static_cast<Bridge *>(p);
            if (b.sound && (!b.cb.muted || !b.cb.muted())) b.sound->play(bytes, size);
            return 0;
        } catch (...) {
            auto& b = *static_cast<Bridge *>(p);
            b.sound.reset();
            try { b.cb.status("音频设备不可用，继续显示画面"); } catch (...) {}
            return 0;
        }
    };
    options.video = [](void *p, const uint8_t *bytes, size_t size, int64_t stamp) -> int32_t {
        try {
            auto &b = *static_cast<Bridge *>(p);
            b.decoder->decode(bytes, size, stamp, [&](const video::FrameView& decoded) {
                if (!b.visible()) {
                    for (auto& frame : b.frames) if (frame.use_count() == 1) frame.reset();
                    video::copy_nv12(decoded, b.pending);
                } else if (b.present(decoded)) {
                    if (!b.pending.nv12.empty()) b.pending = {};
                } else {
                    video::copy_nv12(decoded, b.pending);
                }
            });
            return 0;
        } catch (...) {
            return -1;
        }
    };
    options.status = [](void *p, const char *code) {
        auto &b = *static_cast<Bridge *>(p);
        try {
            auto text = netgo::remote::accessMessage(code);
            if (std::string_view(code) == "remote_connected")
                text += (b.capabilities & NG_REMOTE_AUDIO) && !b.sound
                    ? "（声音不可用）" : "，按 F11 切换全屏";
            b.cb.status(text);
        } catch (...) {
        }
    };
    ng_remote_client *raw = nullptr;
    const auto result = bridge.cb.direct
        ? ng_direct_client_create(&options, bridge.cb.direct, hostID.c_str(), &raw)
        : ng_remote_client_create(&options, &raw);
    if (result != NG_REMOTE_CLIENT_OK)
        throw Error(netgo::remote::accessMessage(bridge.cb.direct ? "remote_invalid_invitation" : "remote_client_failed"));
    std::unique_ptr<ng_remote_client, decltype(&ng_remote_client_destroy)> client(raw,
                                                                                  ng_remote_client_destroy);
    bridge.client = raw;
    ng_remote_client_run(client.get());
}
} // namespace netgo::desktop
