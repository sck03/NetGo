#include "direct_device.hpp"
#include "startup.hpp"
#include "remote_video_profile.hpp"
#include "netgo_remote.h"
#include <bcrypt.h>
#include <iphlpapi.h>

namespace netgo::desktop {
namespace {
constexpr auto identityTarget = "direct-v1/identity";
constexpr auto grantTarget = "direct-v1/approved-device";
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
    if (saved.is_object() && saved.contains("host") && saved["host"] == code() &&
        saved["peer"].is_string() && !saved["peer"].get_ref<const std::string&>().empty() &&
        saved["caps"].is_number_unsigned() && saved["caps"] <= NG_REMOTE_ALL_CAPABILITIES &&
        (saved["caps"].get<uint32_t>() & NG_REMOTE_VIEW))
        grant = std::move(saved);
}
std::string DirectDevice::invitation(const std::string &address) const {
    char text[NG_DIRECT_INVITATION_SIZE]{};
    if (ng_direct_invitation(key(), address.c_str(), NG_DIRECT_PORT, text, sizeof(text)))
        throw Error("请先选择可用的本机地址");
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
bool DirectDevice::permits(const std::string &peer, uint32_t caps) const {
    return grant.is_object() && grant.at("peer") == peer && !(caps & ~permissions());
}
std::string DirectDevice::trusted() const { return grant.is_object() ? grant.at("peer").get<std::string>() : ""; }
void DirectDevice::remember(const std::string &peer, uint32_t caps) {
    if (!resumeAddress().empty()) setResume({}); // Never transfer login consent to a replacement grant.
    Json next = {{"host", code()}, {"peer", peer}, {"caps", caps}};
    credentialWrite(grantTarget, next.dump());
    grant = std::move(next);
}
std::string DirectDevice::resumeAddress() const {
    if (!grant.is_object() || !grant.contains("resume") || !grant.at("resume").is_string()) return {};
    return grant.at("resume").get<std::string>();
}
void DirectDevice::setResume(const std::string &address) {
    if (trusted().empty()) throw Error("请先明确授权一个控制端");
    if (!address.empty()) invitation(address);
    auto next = grant;
    next["resume"] = address;
    // The login item alone never enables listening. Disable the grant first on opt-out.
    if (!address.empty()) directStartup(true);
    try { credentialWrite(grantTarget, next.dump()); }
    catch (...) {
        if (!address.empty()) { try { directStartup(false); } catch (...) {} }
        throw;
    }
    grant = std::move(next);
    if (address.empty()) directStartup(false);
}
void DirectDevice::forget() {
    const bool resume = !resumeAddress().empty();
    credentialDelete(grantTarget);
    grant = nullptr;
    if (resume) directStartup(false);
}
} // namespace netgo::desktop
