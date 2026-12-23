#include "direct.hpp"
#include "remote_files.hpp"
#include "netgo_remote_clock.hpp"
#include <algorithm>
#include <charconv>
#include <openssl/evp.h>
#include <openssl/rand.h>
#include <stdexcept>

namespace netgo::remote {
DirectKey::~DirectKey() { OPENSSL_cleanse(seed.data(), seed.size()); }
void DirectEndpoint::parse(const std::string &invitation) {
    constexpr auto invalid = "remote_invalid_invitation";
    if (invitation.size() >= NG_DIRECT_INVITATION_SIZE || invitation.compare(0, 5, "NGD1@")) throw std::invalid_argument(invalid);
    auto at = invitation.find('@', 5);
    if (at == std::string::npos || at <= 5 || at > 50) throw std::invalid_argument(invalid);
    ip = invitation.substr(5, at - 5);
    auto next = invitation.find('@', at + 1);
    if (next == std::string::npos || next > at + 6) throw std::invalid_argument(invalid);
    const char *end = invitation.data() + next;
    auto value = std::from_chars(invitation.data() + at + 1, end, port);
    if (value.ec != std::errc{} || value.ptr != end || !validEndpoint(ip, port)) throw std::invalid_argument(invalid);
    auto code = invitation.substr(next + 1);
    auto bytes = decode64(code, pin.size());
    if (bytes.size() != pin.size() || encode64(bytes.data(), bytes.size()) != code || code == local->code)
        throw std::invalid_argument(invalid);
    std::copy(bytes.begin(), bytes.end(), pin.begin());
}
void DirectLease::heartbeat() { observed = monotonic_time_ms(); }
bool DirectLease::check(uint32_t need) const {
    const auto last = observed.load();
    return !closed && (caps & need) == need && monotonic_time_ms() - last < 15000;
}
} // namespace netgo::remote

extern "C" ng_direct_identity *ng_direct_identity_create(const uint8_t *seed, size_t size) {
    using namespace netgo::remote;
    if (seed ? size != 32 : size != 0) return nullptr;
    try {
        auto key = std::make_shared<DirectKey>();
        if (seed) std::copy_n(seed, size, key->seed.begin());
        else if (RAND_priv_bytes(key->seed.data(), int(key->seed.size())) != 1) return nullptr;
        std::unique_ptr<EVP_PKEY, decltype(&EVP_PKEY_free)> pk(
            EVP_PKEY_new_raw_private_key(EVP_PKEY_ED25519, nullptr, key->seed.data(), key->seed.size()), EVP_PKEY_free);
        Key pub{};
        auto n = pub.size();
        if (!pk || EVP_PKEY_get_raw_public_key(pk.get(), pub.data(), &n) != 1 || n != pub.size()) return nullptr;
        key->code = encode64(pub.data(), n);
        return new ng_direct_identity{std::move(key)};
    } catch (...) { return nullptr; }
}
extern "C" const char *ng_direct_public_code(const ng_direct_identity *identity) {
    return identity ? identity->key->code.c_str() : nullptr;
}
extern "C" int32_t ng_direct_invitation(const ng_direct_identity *identity, const char *ip, uint16_t port,
                                          char *out, size_t capacity) {
    if (!identity || !ip || !out || !capacity) return -1;
    out[0] = 0;
    try {
        if (!netgo::remote::validEndpoint(ip, port)) return -1;
        const auto value = std::string("NGD1@") + ip + "@" + std::to_string(port) + "@" + identity->key->code;
        if (value.size() >= capacity) return -1;
        std::copy_n(value.c_str(), value.size() + 1, out);
        return 0;
    } catch (...) { return -2; }
}
extern "C" int32_t ng_direct_invitation_address(const ng_direct_identity *identity, const char *invitation,
                                                char *out, size_t capacity) {
    if (!out || !capacity) return -1;
    out[0] = 0;
    if (!identity || !invitation) return -1;
    try {
        netgo::remote::DirectEndpoint endpoint;
        endpoint.local = identity->key;
        endpoint.parse(invitation);
        if (endpoint.ip.size() >= capacity) return -1;
        std::copy_n(endpoint.ip.c_str(), endpoint.ip.size() + 1, out);
        return 0;
    } catch (...) { return -1; }
}
extern "C" void ng_direct_identity_destroy(ng_direct_identity *identity) { delete identity; }
