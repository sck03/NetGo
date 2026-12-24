#include "netgo_remote_device.h"
#include "netgo_remote.h"
#include <nlohmann/json.hpp>
#include <openssl/crypto.h>
#include <openssl/rand.h>
#include <array>
#include <ctime>
#include <cstring>
#include <map>
#include <memory>
#include <mutex>
#include <stdexcept>

using Json = nlohmann::json;
namespace {
constexpr const char *identityName = "direct-v1/identity";
constexpr const char *grantsName = "direct-v3/approved-devices";
constexpr int64_t day = 86400;
struct Failure { int32_t code; };
void require(bool ok, int32_t code = NG_DIRECT_DEVICE_INVALID) { if (!ok) throw Failure{code}; }
struct Grant { uint32_t caps; int64_t issued, expires; };
using Grants = std::map<std::string, Grant>;
bool peerValid(const std::string &peer, const std::string &self) {
    return peer != self && peer.size() == 43 &&
        peer.find_first_not_of("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_") == std::string::npos;
}
bool live(const Grant &g, int64_t now) { return now >= g.issued && now < g.expires; }
template<class Work> int32_t attempt(Work work) {
    try { return work(); } catch (const Failure &e) { return e.code; } catch (...) { return NG_DIRECT_DEVICE_STORAGE; }
}
}
struct ng_direct_device {
    ng_direct_device_options options;
    std::unique_ptr<ng_direct_identity, decltype(&ng_direct_identity_destroy)> identity{nullptr, ng_direct_identity_destroy};
    std::mutex mutex;
    Grants grants;
    std::string resume, mapping;
    std::string code() const { return ng_direct_public_code(identity.get()); }
    std::string read(const char *name, size_t capacity) {
        std::string value(capacity, '\0'); size_t size = 0;
        require(options.read(options.context, name, reinterpret_cast<uint8_t *>(value.data()), capacity, &size) == 0 &&
                size <= capacity, NG_DIRECT_DEVICE_STORAGE);
        value.resize(size); return value;
    }
    void write(const char *name, const std::string &value) {
        require(options.write(options.context, name, reinterpret_cast<const uint8_t *>(value.data()), value.size()) == 0,
                NG_DIRECT_DEVICE_STORAGE);
    }
    Json state(const Grants &value, const std::string &address, const std::string &external) const {
        Json devices = Json::object();
        for (const auto &[peer, grant] : value)
            devices[peer] = {{"caps", grant.caps}, {"issued", grant.issued}, {"expires", grant.expires}};
        return {{"host", code()}, {"devices", devices}, {"resume", address}, {"mapping", external}};
    }
    void endpoint(const std::string &address, const std::string &external) const {
        char invitation[NG_DIRECT_INVITATION_SIZE]{};
        require(address.find('\0') == std::string::npos && external.find('\0') == std::string::npos &&
            !ng_direct_make_invitation(identity.get(), address.c_str(), NG_DIRECT_PORT, external.c_str(), invitation, sizeof(invitation)));
    }
    void persist(Grants next, std::string address, std::string external) {
        const bool enable = resume.empty() && !address.empty(), disable = address.empty();
        if (enable) require(options.startup && options.startup(options.context, 1) == 0, NG_DIRECT_DEVICE_STARTUP);
        try { write(grantsName, next.empty() ? std::string() : state(next, address, external).dump()); }
        catch (...) {
            if (enable) options.startup(options.context, 0);
            throw;
        }
        grants = std::move(next); resume = std::move(address); mapping = std::move(external);
        if (disable && options.startup) require(options.startup(options.context, 0) == 0, NG_DIRECT_DEVICE_STARTUP);
    }
};
extern "C" int32_t ng_direct_device_create(const ng_direct_device_options *options, ng_direct_device **out) {
    if (!out) return NG_DIRECT_DEVICE_INVALID;
    *out = nullptr;
    return attempt([&]() -> int32_t {
        require(options && options->struct_size == sizeof(*options) && options->abi_version == NG_DIRECT_DEVICE_ABI &&
                options->read && options->write);
        auto device = std::make_unique<ng_direct_device>(); device->options = *options;
        auto seed = device->read(identityName, 32);
        struct Wipe { std::string &seed; ~Wipe() { if (!seed.empty()) OPENSSL_cleanse(seed.data(), seed.size()); } } wipe{seed};
        if (seed.empty()) {
            seed.resize(32); require(RAND_bytes(reinterpret_cast<uint8_t *>(seed.data()), 32) == 1, NG_DIRECT_DEVICE_STORAGE);
            device->write(identityName, seed);
        }
        require(seed.size() == 32, NG_DIRECT_DEVICE_STORAGE);
        device->identity.reset(ng_direct_identity_create(reinterpret_cast<const uint8_t *>(seed.data()), seed.size()));
        require(bool(device->identity), NG_DIRECT_DEVICE_STORAGE);
        const auto saved = device->read(grantsName, NG_DIRECT_DEVICE_SNAPSHOT_SIZE);
        if (!saved.empty()) {
            const auto state = Json::parse(saved, nullptr, false);
            require(state.is_object() && state.contains("host") && state.at("host").is_string() && state.contains("devices") &&
                    state.at("devices").is_object() && state.at("devices").size() <= NG_DIRECT_DEVICE_MAX_GRANTS &&
                    state.contains("resume") && state.at("resume").is_string() && state.contains("mapping") &&
                    state.at("mapping").is_string(), NG_DIRECT_DEVICE_STORAGE);
            if (state.at("host") != device->code()) {
                if (options->startup) options->startup(options->context, 0);
                *out = device.release(); return NG_DIRECT_DEVICE_OK;
            }
            const auto now = std::time(nullptr); require(now >= 0, NG_DIRECT_DEVICE_STORAGE);
            for (const auto &[peer, value] : state.at("devices").items()) {
                require(peerValid(peer, device->code()) && value.is_object(), NG_DIRECT_DEVICE_STORAGE);
                for (const auto *field : {"caps", "issued", "expires"})
                    require(value.contains(field) && value.at(field).is_number_unsigned(), NG_DIRECT_DEVICE_STORAGE);
                require(value.at("caps").get<uint64_t>() <= NG_REMOTE_ALL_CAPABILITIES &&
                        value.at("issued").get<uint64_t>() <= uint64_t(INT64_MAX) &&
                        value.at("expires").get<uint64_t>() <= uint64_t(INT64_MAX), NG_DIRECT_DEVICE_STORAGE);
                Grant grant{value.at("caps").get<uint32_t>(), value.at("issued").get<int64_t>(), value.at("expires").get<int64_t>()};
                require(ng_remote_capabilities_valid(grant.caps) && grant.issued > 0 && grant.expires > grant.issued &&
                        grant.expires - grant.issued <= 30 * day, NG_DIRECT_DEVICE_STORAGE);
                if (live(grant, now)) device->grants.emplace(peer, grant);
            }
            auto address = state.at("resume").get<std::string>(), mapping = state.at("mapping").get<std::string>();
            if (!address.empty() && !device->grants.empty() && options->startup) {
                try { device->endpoint(address, mapping); device->resume = address; device->mapping = mapping; }
                catch (const Failure &) { if (options->startup) options->startup(options->context, 0); }
            }
        }
        *out = device.release(); return NG_DIRECT_DEVICE_OK;
    });
}
extern "C" void ng_direct_device_destroy(ng_direct_device *device) { delete device; }
extern "C" const ng_direct_identity *ng_direct_device_identity(const ng_direct_device *device) {
    return device ? device->identity.get() : nullptr;
}
extern "C" int32_t ng_direct_device_snapshot(ng_direct_device *device, char *out, size_t capacity, size_t *size) {
    if (size) *size = 0;
    return attempt([&]() -> int32_t {
        require(device && out && size); std::lock_guard lock(device->mutex);
        Grants current; const auto now = std::time(nullptr);
        for (const auto &[peer, grant] : device->grants) if (live(grant, now)) current.emplace(peer, grant);
        const auto text = device->state(current, current.empty() ? "" : device->resume,
                                       current.empty() ? "" : device->mapping).dump();
        require(text.size() < capacity); std::memcpy(out, text.c_str(), text.size() + 1); *size = text.size(); return 0;
    });
}
extern "C" int32_t ng_direct_device_permits_at(ng_direct_device *device, const char *peer, uint32_t caps, int64_t now, int64_t *expires) {
    if (expires) *expires = 0;
    if (!device || !peer || !ng_remote_capabilities_valid(caps)) return 0;
    std::lock_guard lock(device->mutex); const auto found = device->grants.find(peer);
    if (found == device->grants.end() || !live(found->second, now) || (caps & ~found->second.caps)) return 0;
    if (expires) *expires = found->second.expires;
    return 1;
}
extern "C" int32_t ng_direct_device_permits(ng_direct_device *device, const char *peer, uint32_t caps, int64_t *expires) {
    return ng_direct_device_permits_at(device, peer, caps, std::time(nullptr), expires);
}
extern "C" int32_t ng_direct_device_remember(ng_direct_device *device, const char *peer, uint32_t caps, uint32_t days) {
    return attempt([&]() -> int32_t {
        require(device && peer && ng_remote_capabilities_valid(caps) && (days == 1 || days == 7 || days == 30));
        std::lock_guard lock(device->mutex); require(peerValid(peer, device->code()));
        const auto now = std::time(nullptr); require(now > 0, NG_DIRECT_DEVICE_STORAGE);
        auto next = device->grants;
        for (auto i = next.begin(); i != next.end();) if (!live(i->second, now)) i = next.erase(i); else ++i;
        next[peer] = {caps, now, now + days * day}; require(next.size() <= NG_DIRECT_DEVICE_MAX_GRANTS, NG_DIRECT_DEVICE_LIMIT);
        device->persist(std::move(next), {}, {}); return 0;
    });
}
extern "C" int32_t ng_direct_device_revoke(ng_direct_device *device, const char *peer) {
    return attempt([&]() -> int32_t {
        require(device && peer); std::lock_guard lock(device->mutex); auto next = device->grants;
        require(next.erase(peer) != 0); device->persist(std::move(next), {}, {}); return 0;
    });
}
extern "C" int32_t ng_direct_device_expire_at(ng_direct_device *device, int64_t now) {
    return attempt([&]() -> int32_t {
        require(device && now >= 0); std::lock_guard lock(device->mutex); auto next = device->grants;
        for (auto i = next.begin(); i != next.end();) if (!live(i->second, now)) i = next.erase(i); else ++i;
        if (next.size() == device->grants.size()) return 0;
        const bool empty = next.empty();
        device->persist(std::move(next), empty ? "" : device->resume, empty ? "" : device->mapping); return 1;
    });
}
extern "C" int32_t ng_direct_device_expire(ng_direct_device *device) {
    return ng_direct_device_expire_at(device, std::time(nullptr));
}
extern "C" int32_t ng_direct_device_set_resume(ng_direct_device *device, const char *address, const char *mapping) {
    return attempt([&]() -> int32_t {
        require(device && address && mapping); std::lock_guard lock(device->mutex);
        if (*address) {
            require(!device->grants.empty()); const auto now = std::time(nullptr);
            for (const auto &[_, grant] : device->grants) require(live(grant, now));
            device->endpoint(address, mapping);
        } else require(!*mapping);
        device->persist(device->grants, address, mapping); return 0;
    });
}
