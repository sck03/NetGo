#include "netgo_remote_direct.h"
#include "netgo_remote.h"
#include "remote_transport.hpp"
#include <atomic>
#include <chrono>
#include <ctime>
#include <iostream>
#include <thread>
#ifdef _WIN32
#include <winsock2.h>
#endif
using namespace std::chrono_literals;
namespace {
std::atomic_int prompts{}, opened{}, closed{}, frames{}, connected{};
std::atomic_bool ready{}, approve{}, denied{};
std::string expected;
void check(bool ok, const char *what) {
    if (!ok) { std::cerr << what << std::endl; std::abort(); }
}
void status(void *, const char *code) {
    if (std::string(code) == "remote_host_waiting") ready = true;
    else std::cerr << code << std::endl;
}
void wait(const std::function<bool()> &done) {
    for (int i = 0; i < 500 && !done(); ++i) std::this_thread::sleep_for(10ms);
    check(done(), "timed out");
}
uint16_t freePort() {
    netgo::remote::Listener probe("127.0.0.1", 0, {}, [] { return true; });
    return probe.port();
}
}
int main() {
#ifdef _WIN32
    WSADATA data{};
    check(!WSAStartup(MAKEWORD(2,2), &data), "winsock");
#endif
    std::array<uint8_t, 32> seed{};
    seed[0] = 42;
    auto *local = ng_direct_identity_create(nullptr, 0), *peer = ng_direct_identity_create(seed.data(), seed.size());
    check(local && peer && !ng_direct_identity_create(nullptr, 32), "identities");
    expected = ng_direct_public_code(peer);
    ng_direct_identity_destroy(peer);
    peer = ng_direct_identity_create(seed.data(), seed.size());
    check(peer && expected == ng_direct_public_code(peer) && !ng_direct_identity_create(seed.data(), 31),
          "restored identity");
    const auto port = freePort();
    const auto prefix = "NGD1@127.0.0.1@" + std::to_string(port) + "@";
    const auto invite = prefix + ng_direct_public_code(local);
    char text[NG_DIRECT_INVITATION_SIZE]{};
    auto make = [&](const char *mapping) {
        return ng_direct_make_invitation(local, "127.0.0.1", port, mapping, text, sizeof(text));
    };
    check(!make(nullptr) && invite == text && !make("") && invite == text, "roundtrip");
    for (auto bad : {"@1", "127.0.0.1", "127.0.0.1@", "127.0.0.1@0", "127.0.0.1@000001", "127.0.0.1@65536",
                     "127.0.0.1@1@2", "host@12", "127.0.0.1@12x", "[::1]@12", "::@12"})
        check(make(bad) && !*text, "malformed mapping");
    check(!make("2001:db8::1@41000") && std::string(text) == std::string("NGD1@2001:db8::1@41000@") + ng_direct_public_code(local), "IPv6 mapping");
    char address[46]{};
    auto inspect = [&](const char *value) { return ng_direct_invitation_address(peer, value, address, sizeof(address)); };
    check(!inspect(text) && std::string(address) == "2001:db8::1", "IPv6 preflight");
    check(!inspect(invite.c_str()) && std::string(address) == "127.0.0.1", "IPv4 preflight");
    check(ng_direct_invitation_address(peer, text, address, 4) && !*address, "preflight short buffer");
    check(inspect(nullptr) && inspect((prefix + expected).c_str()) && inspect((invite + "@").c_str()) && !*address,
          "preflight accepted invalid or local invitation");
    check(ng_direct_make_invitation(local, "127.0.0.1", port, nullptr, text, 4) && !*text, "short buffer");
    ng_remote_host_options h{};
    h.struct_size = sizeof(h); h.abi_version = NG_REMOTE_HOST_ABI;
    h.name = "loopback"; h.platform = "windows"; h.capabilities = NG_REMOTE_VIEW;
    h.active = [](void *) -> int32_t { return 1; };
    h.status = status;
    h.open = [](void *, uint32_t caps, uint32_t *w, uint32_t *height, uint32_t *fps) -> int32_t {
        check(caps == NG_REMOTE_VIEW && approve, "media before consent");
        ++opened; *w = *height = 64; *fps = 30; return 0;
    };
    h.poll = [](void *, uint32_t *, uint8_t *packet, size_t, size_t *size) -> int32_t {
        packet[0] = 1; *size = 1; std::this_thread::sleep_for(10ms); return 0;
    };
    h.close = [](void *) { ++closed; };
    ng_remote_host *host = nullptr;
    auto create = [&] { return ng_direct_host_create(&h, local, "127.0.0.1", port, &host); };
    check(create() && !host, "missing consent accepted");
    h.consent = [](void *, const char *code, uint32_t caps, int64_t *expires) -> int32_t {
        check(expected == code && caps == NG_REMOTE_VIEW, "peer identity / caps");
        check(expires && !*expires, "deadline leaked across sessions");
        const auto sequence = ++prompts;
        if (sequence == 2) *expires = std::time(nullptr) - 1;
        if (sequence == 3) *expires = std::time(nullptr) + 2;
        return approve ? 1 : 0;
    };
    h.unattended = 1;
    check(create() && !host, "inherited site permissions");
    h.unattended = 0;
    for (const auto *ip : {"0.0.0.0", "::", "::ffff:127.0.0.1", "224.0.0.1", "255.255.255.255", "ff02::1", "abc", "127.0.0.1@1"}) {
        check(ng_direct_make_invitation(local, ip, port, nullptr, text, sizeof(text)), "invalid advertised IP");
        check(ng_direct_make_invitation(local, ip, port, "192.0.2.1@1", text, sizeof(text)), "mapping hid invalid bind IP");
        check(ng_direct_host_create(&h, local, ip, port, &host) && !host, "invalid bind IP");
    }
    check(!create(), "host");
    ng_direct_identity_destroy(local);
    std::thread serving([&] { check(!ng_remote_host_run(host), "host run"); });
    wait([] { return ready.load(); });
    ng_remote_client_options v{};
    v.struct_size = sizeof(v); v.abi_version = NG_REMOTE_CLIENT_ABI;
    v.capabilities = NG_REMOTE_VIEW | NG_REMOTE_INPUT; v.active = h.active;
    v.status = [](void *, const char *code) {
        if (std::string(code) == "remote_consent_denied") denied = true;
        status(nullptr, code);
    };
    v.format = [](void *, uint32_t, uint32_t, uint32_t, uint32_t caps) -> int32_t {
        check(caps == NG_REMOTE_VIEW, "permissions expanded"); ++connected; return 0;
    };
    v.video = [](void *, const uint8_t *, size_t n, int64_t) -> int32_t { if (n == 1) ++frames; return 0; };
    ng_remote_client *client = nullptr;
    auto viewer = [&](const std::string &value) { return ng_direct_client_create(&v, peer, value.c_str(), &client); };
    check(viewer("bad") && viewer(prefix + expected) && viewer(invite + "@"), "invalid invitation");
    for (const auto *bad : {"NGD1@host@1@", "NGD1@::@1@", "NGD1@::1@0@", "NGD1@::1@65536@"})
        check(inspect((bad + invite.substr(prefix.size())).c_str()) && viewer(bad + invite.substr(prefix.size())) && !client,
              "invalid target");
    auto *wrong = ng_direct_identity_create(nullptr, 0);
    check(!viewer(prefix + ng_direct_public_code(wrong)) && ng_remote_client_run(client) != 0 && !prompts,
          "wrong pin");
    ng_remote_client_destroy(client); ng_direct_identity_destroy(wrong);
    check(!viewer(invite) && ng_remote_client_run(client) != 0 && prompts == 1 && denied && !opened, "refusal");
    ng_remote_client_destroy(client);
    approve = true;
    check(!viewer(invite) && ng_remote_client_run(client) != 0 && !opened, "expired grant opened media");
    ng_remote_client_destroy(client);
    check(!viewer(invite), "time-limited viewer");
    std::thread timed([&] { ng_remote_client_run(client); });
    wait([] { return frames > 0; });
    wait([] { return closed == 1; });
    timed.join();
    ng_remote_client_destroy(client);
    frames = 0;
    check(!viewer(invite), "viewer");
    ng_direct_identity_destroy(peer);
    std::thread viewing([&] { ng_remote_client_run(client); });
    wait([] { return frames >= 3; });
    // Keep the real TLS session alive across the 15 s deadline; both ping and echo must run.
    std::this_thread::sleep_for(15500ms);
    const auto before = frames.load();
    wait([before] { return frames >= before + 3; });
    ng_remote_host_cancel(host);
    serving.join(); viewing.join();
    check(closed == 2 && opened == 2 && connected == 2 && prompts == 4, "lifecycle");
    ng_remote_client_destroy(client); ng_remote_host_destroy(host);
#ifdef _WIN32
    WSACleanup();
#endif
}
