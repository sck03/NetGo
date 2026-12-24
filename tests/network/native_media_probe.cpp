// Manual two-device probe. Uses the production capture/decoder adapters and an
// isolated desktop; no site credentials, persisted grants or automatic startup.
#include "netgo_remote_direct.h"
#include "netgo_remote.h"
#include <array>
#include <chrono>
#include <cstring>
#include <cstdlib>
#include <filesystem>
#include <iostream>
#include <memory>
#include <stdexcept>
#ifdef _WIN32
#include "remote_runtime.hpp"
#else
#include "host.hpp"
#include <X11/Xlib.h>
#endif

namespace {
using Clock = std::chrono::steady_clock;
Clock::time_point until, started;
unsigned frames = 0, inputs = 0;
bool capabilities_ok = true;
bool live() { return Clock::now() < until; }
void status(const std::string &text) { std::cout << text << std::endl; }
using Identity = std::unique_ptr<ng_direct_identity, decltype(&ng_direct_identity_destroy)>;
Identity identity(bool host) {
    // Public test fixtures, never used as product identities. Only run on an isolated desktop.
    std::array<uint8_t, 32> seed;
    seed.fill(host ? 17 : 33);
    Identity key(ng_direct_identity_create(seed.data(), seed.size()), ng_direct_identity_destroy);
    if (!key) throw std::runtime_error("identity creation failed");
    return key;
}
void frame() {
    if (!frames++) std::cout << "FIRST_FRAME_MS="
        << std::chrono::duration_cast<std::chrono::milliseconds>(Clock::now() - started).count() << std::endl;
}
int32_t input(char *out, size_t capacity, size_t *size) {
    *size = 0;
    if (frames < 2 || inputs) return 0;
    constexpr char event[] = "[{\"type\":\"move\",\"x\":400,\"y\":240}]";
    if (sizeof(event) - 1 > capacity) return -1;
    std::memcpy(out, event, sizeof(event) - 1);
    *size = sizeof(event) - 1;
    ++inputs;
    return 0;
}
constexpr uint32_t caps = NG_REMOTE_VIEW | NG_REMOTE_INPUT;
void host(const ng_direct_identity *key, const std::string &address, uint16_t port) {
    const auto peer = identity(false);
    const std::string expected = ng_direct_public_code(peer.get());
    char invitation[NG_DIRECT_INVITATION_SIZE]{};
    if (ng_direct_make_invitation(key, address.c_str(), port, nullptr, invitation, sizeof(invitation)))
        throw std::runtime_error("invalid listener");
    std::cout << "INVITATION=" << invitation << std::endl;
#ifdef _WIN32
    netgo::video::MediaRuntime media;
    netgo::desktop::HostCallbacks cb;
    cb.running = live;
    cb.status = status;
    cb.direct = key;
    cb.bindAddress = address;
    // The Windows production adapter currently uses the fixed direct port.
    if (port != NG_DIRECT_PORT) throw std::runtime_error("Windows requires the direct port");
    cb.consent = [&](const std::string &code, uint32_t requested, int64_t *expiry) {
        if (expiry) *expiry = 0;
        return code == expected && requested == caps;
    };
    netgo::desktop::host(media, {}, std::move(cb));
#else
    struct Context { netgo::desktop_linux::HostPlatform media; std::string expected; } context{{}, expected};
    const char *root = std::getenv("NETGO_MEDIA_PROBE_ROOT");
    if (!root) throw std::runtime_error("set NETGO_MEDIA_PROBE_ROOT to the test directory");
    const auto available = context.media.prepare(caps, std::filesystem::path(root) / "portal", false, live);
    const auto exchange = std::filesystem::path(root) / "exchange";
    std::filesystem::create_directories(exchange);
    ng_remote_host_options o{};
    o.struct_size = sizeof(o); o.abi_version = NG_REMOTE_HOST_ABI;
    o.name = "Linux media probe"; o.platform = "linux";
    o.exchange_directory = exchange.c_str(); o.capabilities = available & caps; o.context = &context;
    o.active = [](void *) -> int32_t { return live(); };
    o.consent = [](void *p, const char *code, uint32_t requested, int64_t *expiry) -> int32_t {
        if (expiry) *expiry = 0;
        return static_cast<Context *>(p)->expected == code && requested == caps;
    };
    o.open = [](void *p, uint32_t c, uint32_t *w, uint32_t *h, uint32_t *fps) -> int32_t {
        try { static_cast<Context *>(p)->media.open(c, *w, *h, *fps); return 0; }
        catch (const std::exception &e) { status(e.what()); return -1; }
    };
    o.poll = [](void *p, uint32_t *kind, uint8_t *out, size_t capacity, size_t *size) -> int32_t {
        *kind = 5;
        return static_cast<Context *>(p)->media.poll(out, capacity, *size) ? 0 : -1;
    };
    o.request_keyframe = [](void *p) -> int32_t { static_cast<Context *>(p)->media.requestKeyframe(); return 0; };
    o.input = [](void *p, const char *json, size_t size, int32_t (*allowed)(void *), void *activity) -> int32_t {
        try { return static_cast<Context *>(p)->media.input(netgo::desktop_linux::Json::parse(json, json + size),
            [=] { return allowed(activity) != 0; }); } catch (...) { return -1; }
    };
    o.close = [](void *p) { static_cast<Context *>(p)->media.close(); };
    o.status = [](void *, const char *text) { status(text); };
    ng_remote_host *raw = nullptr;
    if (ng_direct_host_create(&o, key, address.c_str(), port, &raw)) throw std::runtime_error("host creation failed");
    std::unique_ptr<ng_remote_host, decltype(&ng_remote_host_destroy)> session(raw, ng_remote_host_destroy);
    if (ng_remote_host_run(raw)) throw std::runtime_error("host failed");
#endif
}
void viewer(const ng_direct_identity *key, const std::string &invitation) {
#ifdef _WIN32
    netgo::video::MediaRuntime media;
    netgo::desktop::ViewerCallbacks cb;
    cb.running = live; cb.status = status; cb.direct = key; cb.inputs = input;
    cb.displayActive = [] { return true; };
    cb.present = [](auto image) { if (image && !image->bgra.empty()) frame(); };
    cb.permissions = [](uint32_t c) { capabilities_ok = c == caps; };
    cb.commands = [] { return std::vector<netgo::Json>{}; };
    cb.event = [](netgo::Json event) { status(event.dump()); };
    netgo::desktop::view(media, {}, invitation, caps, std::move(cb));
#else
    netgo::desktop_linux::Decoder decoder;
    ng_remote_client_options o{};
    o.struct_size = sizeof(o); o.abi_version = NG_REMOTE_CLIENT_ABI; o.capabilities = caps; o.context = &decoder;
    o.active = [](void *) -> int32_t { return live(); };
    o.input = [](void *, char *out, size_t capacity, size_t *size) -> int32_t { return input(out, capacity, size); };
    o.format = [](void *, uint32_t w, uint32_t h, uint32_t fps, uint32_t c) -> int32_t {
        std::cout << "FORMAT=" << w << 'x' << h << '@' << fps << std::endl;
        return c == caps ? 0 : -1;
    };
    o.video = [](void *p, const uint8_t *bytes, size_t size, int64_t) -> int32_t {
        try { static_cast<netgo::desktop_linux::Decoder *>(p)->decode(bytes, size, [](auto image) {
            if (image.bgra && !image.bgra->empty()) frame(); }); return NG_REMOTE_VIDEO_ACCEPTED; }
        catch (...) { return NG_REMOTE_VIDEO_FAILED; }
    };
    o.status = [](void *, const char *text) { status(text); };
    ng_remote_client *raw = nullptr;
    if (ng_direct_client_create(&o, key, invitation.c_str(), &raw)) throw std::runtime_error("client creation failed");
    std::unique_ptr<ng_remote_client, decltype(&ng_remote_client_destroy)> session(raw, ng_remote_client_destroy);
    if (ng_remote_client_run(raw)) throw std::runtime_error("client failed");
#endif
    std::cout << "DECODED_FRAMES=" << frames << " INPUT_BATCHES=" << inputs << std::endl;
    if (!capabilities_ok || frames < 5 || !inputs) throw std::runtime_error("insufficient media/input evidence");
}
}
int main(int argc, char **argv) {
    try {
        const bool serving = argc == 5 && std::string(argv[1]) == "host";
        if (!serving && !(argc == 4 && std::string(argv[1]) == "viewer"))
            throw std::runtime_error("host <numeric address> <port> <seconds> | viewer <invitation> <seconds>");
        const auto seconds = std::stoul(argv[argc - 1]);
        if (!seconds || seconds > 259200) throw std::runtime_error("invalid duration");
#ifdef _WIN32
        WSADATA sockets{};
        if (WSAStartup(MAKEWORD(2, 2), &sockets)) throw std::runtime_error("Winsock startup failed");
        struct SocketCleanup { ~SocketCleanup() { WSACleanup(); } } cleanup;
#else
        XInitThreads();
#endif
        started = Clock::now(); until = started + std::chrono::seconds(seconds);
        const auto key = identity(serving);
        if (serving) {
            const auto port = std::stoul(argv[3]);
            if (!port || port > 65535) throw std::runtime_error("invalid port");
            host(key.get(), argv[2], uint16_t(port));
        } else viewer(key.get(), argv[2]);
        return 0;
    } catch (const std::exception &e) { std::cerr << e.what() << std::endl; return 1; }
}
