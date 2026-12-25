#include "direct_device.hpp"
#include "startup.hpp"
#include "remote_video_profile.hpp"
#include "netgo_remote.h"
#include <iphlpapi.h>
#include <algorithm>

namespace netgo::desktop {
DirectDevice::DirectDevice() {
    ng_direct_device_options o{}; o.struct_size=sizeof(o); o.abi_version=NG_DIRECT_DEVICE_ABI;
    o.read=[](void *, const char *name, uint8_t *out, size_t capacity, size_t *size) -> int32_t {
        try { auto value=credentialRead(name); struct Wipe { std::string &value; ~Wipe() { wipe(value); } } clear{value};
              if(value.size()>capacity) return -1;
              std::copy(value.begin(),value.end(),out); *size=value.size();return 0; }
        catch(...) { return -1; }
    };
    o.write=[](void *, const char *name, const uint8_t *data, size_t size) -> int32_t {
        try { if(size) credentialWrite(name,std::string(reinterpret_cast<const char *>(data),size));else credentialDelete(name);return 0; }
        catch(...) { return -1; }
    };
    o.startup=[](void *,int32_t enabled) -> int32_t { try {directStartup(enabled);return 0;}catch(...){return -1;} };
    ng_direct_device *raw=nullptr;
    if(ng_direct_device_create(&o,&raw)) throw Error("直连身份或授权存储不可用，身份不会自动重置");
    device.reset(raw); sync();
}
void DirectDevice::sync() {
    char text[NG_DIRECT_DEVICE_SNAPSHOT_SIZE]{}; size_t size=0;
    if(ng_direct_device_snapshot(device.get(),text,sizeof(text),&size)) throw Error("无法读取直连授权");
    const auto saved=Json::parse(text,text+size); grants.clear();
    for(const auto &[peer,value]:saved.at("devices").items()) grants.emplace(peer,DirectGrant{value.at("caps"),value.at("expires")});
    resume=saved.at("resume").get<std::string>();
}
void DirectDevice::check(int32_t result) {
    sync();
    if(result<0) throw Error(result==NG_DIRECT_DEVICE_LIMIT ? "已达 12 台设备上限，请先撤销旧授权" : "设备、权限、期限或存储操作失败，请检查登录启动项和凭据管理器");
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
    return ng_direct_device_permits_at(device.get(),peer.c_str(),caps,now,nullptr)==1;
}
std::optional<DirectGrant> DirectDevice::savedAccess(const std::string &peer, uint32_t offered, int64_t now) const {
    const auto it = grants.find(peer);
    if (it == grants.end()) return std::nullopt;
    const auto allowed = offered & it->second.caps;
    if (!permits(peer, allowed, now)) return std::nullopt;
    return DirectGrant{allowed, it->second.expires};
}
int64_t DirectDevice::nextExpiry() const {
    int64_t next = 0;
    for (const auto &[_, grant] : grants) if (!next || grant.expires < next) next = grant.expires;
    return next;
}
void DirectDevice::remember(const std::string &peer, uint32_t caps, unsigned days) {
    if(peer.find('\0')!=std::string::npos) throw Error("无效设备码");
    check(ng_direct_device_remember(device.get(),peer.c_str(),caps,days));
}
bool DirectDevice::expire(int64_t now) {
    const auto result=ng_direct_device_expire_at(device.get(),now);check(result);return result>0;
}
void DirectDevice::setResume(const std::string &address) {
    if(address.find('\0')!=std::string::npos) throw Error("无效本机 IP");
    check(ng_direct_device_set_resume(device.get(),address.c_str(),""));
}
void DirectDevice::forget(const std::string &peer) {
    if(peer.find('\0')!=std::string::npos) throw Error("无效设备码");
    check(ng_direct_device_revoke(device.get(),peer.c_str()));
}
} // namespace netgo::desktop
