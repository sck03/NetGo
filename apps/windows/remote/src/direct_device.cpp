#include "direct_device.hpp"
#include "startup.hpp"
#include "remote_video_profile.hpp"
#include "netgo_remote.h"
#include <bcrypt.h>
#include <iphlpapi.h>
#include <algorithm>

namespace netgo::desktop {
namespace {
constexpr auto identityTarget = "direct-v1/identity";
constexpr auto grantTarget = "direct-v2/approved-devices";
constexpr int64_t day = 86400;
bool validPeer(const std::string &peer, const std::string &host) {
    return peer != host && peer.size() == 43 &&
        peer.find_first_not_of("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_") == std::string::npos;
}
}
DirectDevice::DirectDevice() {
    auto seed = credentialRead(identityTarget);
    struct Wipe { std::string &seed; ~Wipe() { wipe(seed); } } clear{seed};
    if (seed.empty()) {
        seed.resize(32);
        if (BCryptGenRandom(nullptr, reinterpret_cast<PUCHAR>(seed.data()), 32, BCRYPT_USE_SYSTEM_PREFERRED_RNG))
            throw Error("无法生成直连设备身份");
        credentialWrite(identityTarget, seed);
    }
    identity.reset(ng_direct_identity_create(reinterpret_cast<const uint8_t *>(seed.data()), seed.size()));
    if (!identity) throw Error("无法读取直连设备身份");
    auto saved = Json::parse(credentialRead(grantTarget), nullptr, false);
    if (!saved.is_object() || saved["host"] != code() || !saved["devices"].is_object() ||
        saved["devices"].size() > maxGrants || !saved["resume"].is_string()) return;
    DirectGrants parsed;
    const auto now = std::time(nullptr);
    for (auto &[peer, item] : saved["devices"].items()) {
        if (!validPeer(peer, code()) || !item.is_object() || !item["caps"].is_number_unsigned() ||
            item["caps"].get<uint64_t>() > NG_REMOTE_ALL_CAPABILITIES || !item["expires"].is_number_unsigned() ||
            item["expires"].get<uint64_t>() > uint64_t(now + 30 * day)) return;
        DirectGrant grant{item["caps"].get<uint32_t>(), item["expires"].get<int64_t>()};
        if (!ng_remote_capabilities_valid(grant.caps)) return;
        if (grant.expires > now) parsed.emplace(peer, grant);
    }
    grants = std::move(parsed);
    if (!grants.empty()) {
        const auto address = saved["resume"].get<std::string>();
        if (!address.empty()) {
            try { invitation(address); resume = address; }
            catch (const Error &) {} // A malformed address disables login recovery, never try a different NIC.
        }
    }
}
std::string DirectDevice::invitation(const std::string &address, const std::string &mapping) const {
    char text[NG_DIRECT_INVITATION_SIZE]{};
    if (address.find('\0') != std::string::npos || mapping.find('\0') != std::string::npos ||
        ng_direct_make_invitation(key(), address.c_str(), NG_DIRECT_PORT, mapping.c_str(), text, sizeof(text)))
        throw Error("请检查本机 IP 和可选的对外地址（数字 IP@端口）");
    return text;
}
unsigned DirectDevice::quality() {
    try { return remote::qualityIndex(readFile(dataRoot() / L".direct-quality", 32)); }
    catch (const std::exception &) { return 0; }
}
void DirectDevice::saveQuality(unsigned choice) {
    if (choice >= remote::qualityNames.size()) throw Error("无效画质");
    auto root = dataRoot();
    secureDirectory(root);
    atomicFile(root / L".direct-quality", std::string(remote::qualityNames[choice]));
}
std::vector<std::string> DirectDevice::addresses() {
    std::vector<std::string> result;
    ULONG size = 16384;
    std::vector<unsigned char> buffer(size);
    for (int attempt = 0; attempt < 3; ++attempt) {
        auto *list = reinterpret_cast<IP_ADAPTER_ADDRESSES *>(buffer.data());
        auto rc = GetAdaptersAddresses(AF_UNSPEC, GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST |
            GAA_FLAG_SKIP_DNS_SERVER, nullptr, list, &size);
        if (rc == ERROR_BUFFER_OVERFLOW) { buffer.resize(size); continue; }
        if (rc != NO_ERROR) break;
        for (auto *a = list; a; a = a->Next) {
            if (a->OperStatus != IfOperStatusUp || a->IfType == IF_TYPE_SOFTWARE_LOOPBACK) continue;
            for (auto *u = a->FirstUnicastAddress; u; u = u->Next) {
                if (u->DadState != IpDadStatePreferred) continue;
                char ip[NI_MAXHOST]{};
                if (!getnameinfo(u->Address.lpSockaddr, u->Address.iSockaddrLength,
                    ip, sizeof(ip), nullptr, 0, NI_NUMERICHOST) && !strchr(ip, '%')) result.emplace_back(ip);
            }
        }
        break;
    }
    return result;
}
bool DirectDevice::permits(const std::string &peer, uint32_t caps, int64_t now) const {
    auto it = grants.find(peer);
    return it != grants.end() && now < it->second.expires && ng_remote_capabilities_valid(caps) && !(caps & ~it->second.caps);
}
int64_t DirectDevice::nextExpiry() const {
    int64_t next = 0;
    for (const auto &[_, grant] : grants) if (!next || grant.expires < next) next = grant.expires;
    return next;
}
void DirectDevice::persist(DirectGrants next, std::string address) {
    Json devices = Json::object();
    for (const auto &[peer, grant] : next) devices[peer] = {{"caps", grant.caps}, {"expires", grant.expires}};
    const bool enable = resume.empty() && !address.empty(), disable = !resume.empty() && address.empty();
    if (enable) directStartup(true);
    try {
        if (next.empty()) credentialDelete(grantTarget);
        else credentialWrite(grantTarget, Json{{"host", code()}, {"devices", devices}, {"resume", address}}.dump());
    }
    catch (...) {
        if (enable) { try { directStartup(false); } catch (...) {} }
        throw;
    }
    grants = std::move(next);
    resume = std::move(address);
    if (disable) {
        try { directStartup(false); }
        catch (const std::exception &) { throw Error("授权变更已保存，登录恢复已关闭，但旧启动项未能移除"); }
    }
}
void DirectDevice::remember(const std::string &peer, uint32_t caps, unsigned days) {
    if (!validPeer(peer, code()) || !ng_remote_capabilities_valid(caps) || (days != 1 && days != 7 && days != 30))
        throw Error("设备、权限或期限无效");
    auto next = grants;
    next[peer] = {caps, std::time(nullptr) + days * day};
    if (next.size() > maxGrants) throw Error("已达 12 台设备上限，请先撤销旧授权");
    persist(std::move(next), {});
}
bool DirectDevice::expire(int64_t now) {
    if (grants.empty() || nextExpiry() > now) return false;
    auto next = grants;
    std::erase_if(next, [now](const auto &item) { return item.second.expires <= now; });
    auto address = next.empty() ? std::string() : resume;
    persist(std::move(next), std::move(address));
    return true;
}
void DirectDevice::setResume(const std::string &address) {
    if (!address.empty()) {
        if (grants.empty() || nextExpiry() <= std::time(nullptr)) throw Error("请先明确授权有效的控制端");
        invitation(address);
    }
    persist(grants, address);
}
void DirectDevice::forget(const std::string &peer) {
    auto next = grants;
    if (!next.erase(peer)) throw Error("授权已变更，请重新选择");
    persist(std::move(next), {});
}
} // namespace netgo::desktop
